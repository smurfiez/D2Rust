# Cloudflare Pages static output

`tools/cloudflare-pages/build.sh` builds `d2s-web` for
`wasm32-unknown-unknown` in release mode, generates the wasm-bindgen web glue
(`d2s_web.js`, `d2s_web_bg.wasm`, optional `.d.ts` declarations), optimizes
`d2s_web_bg.wasm` with the pinned `wasm-opt -Oz` **after** bindgen, copies this
tracked `index.html`, and publishes only those static files into the ignored
`artifacts/pages/` directory.

`artifacts/pages/` is a static-asset folder only: no Pages Functions, no
Worker, no server configuration, no account/token, and no D2/D2R media or
`.local/imports` pack content is copied into it. Publication uses a complete
directory swap with rollback (`tools/cloudflare-pages/publish.mjs`), not
per-file replacement of the live directory. The local
`web-host/serve.mjs` host and its optional `--pack-root`/`--pack-provenance`
mounts are development/test tools and are not part of the published static
output.

See [tools/cloudflare-pages/README.md](../../../tools/cloudflare-pages/README.md)
for the pinned tool versions, exact optimizer provisioning, the immutable
25 MiB uncompressed per-file gate, and validation guidance.
