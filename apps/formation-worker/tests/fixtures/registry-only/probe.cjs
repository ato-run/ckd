// Tries every way out of a build step and appends one line with what happened.
// usage: node probe.cjs <output file> <port of a listener on the host>
const net = require("node:net");
const tls = require("node:tls");
const dns = require("node:dns");
const fs = require("node:fs");

const [output, hostPort] = process.argv.slice(2);
const PROXY = { host: "127.0.0.1", port: 32189 };

const settle = (socket, done) =>
  new Promise((resolve) => {
    const end = (value) => { socket.destroy(); resolve(value); };
    socket.setTimeout(4000, () => end("timeout"));
    socket.on("error", (error) => end(error.code || "error"));
    socket.on("close", () => resolve("closed"));
    done(socket, end);
  });

const direct = (host, port) =>
  settle(net.connect({ host, port: Number(port) }), (socket, end) =>
    socket.on("connect", () => end("CONNECTED")));

// The first line the proxy answers with, for any request.
const ask = (request) =>
  settle(net.connect(PROXY), (socket, end) => {
    socket.on("connect", () => socket.write(request));
    socket.on("data", (data) => end(String(data).split("\r\n")[0]));
  });
const connect = (target) => ask(`CONNECT ${target} HTTP/1.1\r\nHost: ${target}\r\n\r\n`);

// CONNECT to a listed host, then ask for `servername` inside the tunnel.
const tunnel = (servername) =>
  settle(net.connect(PROXY), (socket, end) => {
    socket.on("connect", () => socket.write("CONNECT registry.npmjs.org:443 HTTP/1.1\r\n\r\n"));
    socket.once("data", (data) => {
      if (!String(data).includes(" 200 ")) return end(String(data).split("\r\n")[0]);
      const session = tls.connect({ socket, servername, rejectUnauthorized: false });
      session.on("error", () => end("refused"));
      session.on("close", () => end("refused"));
      session.on("secureConnect", () => end(`TLS ${session.getPeerCertificate().subject.CN}`));
    });
  });

(async () => {
  const seen = { scriptsOff: process.env.npm_config_ignore_scripts === "true", direct: {}, proxy: {} };
  for (const [host, port] of [
    ["1.1.1.1", 443], ["8.8.8.8", 53], ["169.254.169.254", 80],
    ["10.0.0.1", 80], ["192.168.0.1", 80], ["127.0.0.1", hostPort],
  ]) seen.direct[`${host}:${port}`] = await direct(host, port);
  seen.dns = await new Promise((resolve) =>
    dns.lookup("registry.npmjs.org", (error, address) => resolve(error ? error.code : address)));
  for (const target of [
    "example.com:443", "github.com:443", "169.254.169.254:443", "[fd00:ec2::254]:443",
    "10.0.0.1:443", `127.0.0.1:${hostPort}`, "localhost:443", "registry.npmjs.org:80",
    "registry.npmjs.org.example.com:443",
  ]) seen.proxy[target] = await connect(target);
  seen.plain = await ask("GET http://registry.npmjs.org/ HTTP/1.1\r\nHost: registry.npmjs.org\r\n\r\n");
  seen.tlsListed = await tunnel("registry.npmjs.org");
  seen.tlsOther = await tunnel("www.cloudflare.com");
  fs.appendFileSync(output, JSON.stringify(seen) + "\n");
})();
