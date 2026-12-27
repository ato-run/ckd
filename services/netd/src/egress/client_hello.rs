//! The server name a TLS client asks for, read from its first flight.
//!
//! A CONNECT target alone does not say who a tunnel talks to: many sites share
//! one address, and the TLS server name picks among them. A gate that allows
//! one host therefore also has to see that the TLS session asks for that host.
//! Nothing is decrypted here; the ClientHello is plain text on the wire.

/// The most bytes a ClientHello may take before the tunnel is refused.
pub(super) const MAX_CLIENT_HELLO_BYTES: usize = 32 * 1024;

const RECORD_HANDSHAKE: u8 = 22;
const HANDSHAKE_CLIENT_HELLO: u8 = 1;
const EXTENSION_SERVER_NAME: u16 = 0;
/// Encrypted ClientHello. It exists to hide the server name, so a hello that
/// carries it cannot be matched against an allowlist.
const EXTENSION_ENCRYPTED_CLIENT_HELLO: u16 = 0xfe0d;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClientHello {
    /// A valid prefix; read more.
    Incomplete,
    /// The one server name the client asks for, lower case.
    ServerName(String),
    /// Not TLS, no server name, or a server name that is hidden.
    Refused,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }
    fn u8(&mut self) -> Option<usize> {
        self.take(1).map(|b| usize::from(b[0]))
    }
    fn u16(&mut self) -> Option<usize> {
        self.take(2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    }
}

/// Read the server name from the bytes a client has sent so far.
pub(super) fn read(bytes: &[u8]) -> ClientHello {
    // The handshake message may be split over several records.
    let mut message = Vec::new();
    let mut rest = Reader(bytes);
    loop {
        if rest.0.first().is_some_and(|kind| *kind != RECORD_HANDSHAKE)
            || rest.0.get(1).is_some_and(|major| *major != 3)
        {
            return ClientHello::Refused;
        }
        let Some(header) = rest.take(5) else {
            return ClientHello::Incomplete;
        };
        let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
        if length == 0 || length > (1 << 14) {
            return ClientHello::Refused;
        }
        let Some(fragment) = rest.take(length) else {
            return ClientHello::Incomplete;
        };
        message.extend_from_slice(fragment);
        if message[0] != HANDSHAKE_CLIENT_HELLO {
            return ClientHello::Refused;
        }
        if message.len() >= 4 {
            let body = usize::from(message[1]) << 16
                | usize::from(message[2]) << 8
                | usize::from(message[3]);
            if body > MAX_CLIENT_HELLO_BYTES {
                return ClientHello::Refused;
            }
            if message.len() >= 4 + body {
                return server_name(&message[4..4 + body])
                    .map_or(ClientHello::Refused, ClientHello::ServerName);
            }
        }
    }
}

fn server_name(body: &[u8]) -> Option<String> {
    let mut hello = Reader(body);
    hello.take(2 + 32)?; // version, random
    let session = hello.u8()?;
    hello.take(session)?;
    let suites = hello.u16()?;
    hello.take(suites)?;
    let compression = hello.u8()?;
    hello.take(compression)?;
    let length = hello.u16()?;
    let mut extensions = Reader(hello.take(length)?);
    let mut found = None;
    while !extensions.0.is_empty() {
        let kind = extensions.u16()? as u16;
        let length = extensions.u16()?;
        let data = extensions.take(length)?;
        match kind {
            EXTENSION_ENCRYPTED_CLIENT_HELLO => return None,
            EXTENSION_SERVER_NAME => {
                // Exactly one host_name entry; a second extension or entry
                // would leave it to the server which of them counts.
                let mut data = Reader(data);
                let list = data.u16()?;
                let mut list = Reader(data.take(list)?);
                let kind = list.u8()?;
                let length = list.u16()?;
                let name = list.take(length)?;
                if kind != 0 || !list.0.is_empty() || !data.0.is_empty() || found.is_some() {
                    return None;
                }
                found = Some(std::str::from_utf8(name).ok()?.to_ascii_lowercase());
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A ClientHello with the given extensions, in one record.
    pub(crate) fn hello(extensions: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut list = Vec::new();
        for (kind, data) in extensions {
            list.extend(kind.to_be_bytes());
            list.extend((data.len() as u16).to_be_bytes());
            list.extend(data);
        }
        let mut body = vec![3, 3];
        body.extend([7; 32]);
        body.push(0);
        body.extend([0, 2, 0x13, 0x01, 1, 0]);
        body.extend((list.len() as u16).to_be_bytes());
        body.extend(list);
        let mut message = vec![1, 0];
        message.extend((body.len() as u16).to_be_bytes());
        message.extend(body);
        let mut record = vec![22, 3, 1];
        record.extend((message.len() as u16).to_be_bytes());
        record.extend(message);
        record
    }

    pub(crate) fn name(host: &str) -> (u16, Vec<u8>) {
        let mut data = ((host.len() + 3) as u16).to_be_bytes().to_vec();
        data.push(0);
        data.extend((host.len() as u16).to_be_bytes());
        data.extend(host.as_bytes());
        (0, data)
    }

    #[test]
    fn reads_the_name_from_any_split_of_the_flight() {
        let bytes = hello(&[(10, vec![0, 2, 0, 29]), name("Registry.npmjs.org")]);
        for end in 0..bytes.len() {
            assert_eq!(read(&bytes[..end]), ClientHello::Incomplete, "{end}");
        }
        let expected = ClientHello::ServerName("registry.npmjs.org".into());
        assert_eq!(read(&bytes), expected);

        // The same message in two records.
        let (first, second) = bytes[5..].split_at(40);
        let mut split = Vec::new();
        for part in [first, second] {
            split.extend([22, 3, 1]);
            split.extend((part.len() as u16).to_be_bytes());
            split.extend(part);
        }
        assert_eq!(read(&split), expected);
    }

    #[test]
    fn refuses_what_it_cannot_name() {
        assert_eq!(read(b"GET / HTTP/1.1\r\n"), ClientHello::Refused);
        assert_eq!(read(&hello(&[])), ClientHello::Refused);
        assert_eq!(
            read(&hello(&[name("a.example"), name("b.example")])),
            ClientHello::Refused
        );
        assert_eq!(
            read(&hello(&[name("a.example"), (0xfe0d, vec![0])])),
            ClientHello::Refused
        );
        // A length that runs past the message is not a name.
        let mut broken = hello(&[name("a.example")]);
        let at = broken.len() - "a.example".len() - 1;
        broken[at] = 0xff;
        assert_eq!(read(&broken), ClientHello::Refused);
    }
}
