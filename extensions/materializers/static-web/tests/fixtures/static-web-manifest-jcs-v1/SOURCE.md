# Static Web Manifest JCS v1 fixture source

- Source repository: `ato-run/ato-contents`
- Source merge commit: `ce10d7350e2bd75173d5b3f12ad52331aa71eaab` (ato-contents PR #3)
- Source directory: `docs/contracts/fixtures/static-web-manifest-jcs-v1/`
- Schema: `ckd.static-web-manifest/v1`
- Source file list: `input.json`, `canonical.json`, `expected.json`.
  `canonical.json` and `expected.json` are byte-identical with the edge's
  copies after the schema rename (ato-contents PR #20). The fixture keeps the
  pre-2026-11 `frame_ancestors` set: those are historical bytes, so the rename
  changes the schema field and nothing else.
- The fixed frame-ancestor corpus lives next to this fixture in
  `../static-web-frame-ancestors-v1/{valid,invalid}.json`: every accepted list
  (the produced set first) and lists that must be refused. The ato-api mirror
  and the ato-contents edge carry byte-identical copies.

The source fixture is copied byte-for-byte from merged `main` to make Rust
producer/Worker canonicalization divergence a test failure.
