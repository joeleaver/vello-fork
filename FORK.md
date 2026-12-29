# This fork

`joeleaver/vello-fork` is rinch's copy of Vello. Its working branch, and the
default branch, is `rinch-patch`; rinch depends on it by a pinned rev. Changes
reach it through pull requests into `rinch-patch`. Nothing from this fork is
filed or pushed upstream to `linebender/vello`.

## CI

The `CI` workflow (`.github/workflows/ci.yml`) is upstream's, with these
changes for the fork:

- It runs on pull requests, on pushes to `rinch-patch` (upstream's `main` is
  kept), nightly and on demand; `rinch-patch` is the default branch, so the
  nightly run tests it. The caches (`Swatinem/rust-cache`) are saved by those pushes, so a
  pull request starts from the last landed build instead of a cold one.
- **`cargo test (workspace units)`** runs every workspace crate's own tests,
  doctests included, on Linux, except the two snapshot crates: `vello_encoding` (the bump-size rules
  and the learned `BumpPolicy` in `config::initial` and `config::learned`),
  `vello_shaders`, `vello_common`, `vello_cpu`, `glifo` and the rest.
  Upstream runs them only in the macOS leg of `cargo test`, inside the same
  step as the snapshot tests, where a snapshot failure hides their result.
- **`cargo test (ubuntu-latest | macos-latest | windows-latest)`** and
  **`cargo test (wasm32, …)`** are the snapshot tests (`vello_tests`,
  `vello_research_tests`), which compare renders against the PNG files in
  `vello_tests/snapshots` and `research/vello_research_tests/snapshots`.
- The hosted runners have no GPU, so each crate with browser tests has a
  `webdriver.json` that passes Chrome `--enable-unsafe-swiftshader`. Without it
  `getContext("webgl2")` returns null there.
- The Zulip failure notice runs only in `linebender/vello`, which has its
  secrets.

## Snapshot images live in Git LFS

The snapshot PNG files are LFS objects (`.gitattributes`). CI fetches them from this
repository's own LFS store, in the `Prime LFS Cache` job, and caches them.

Until 2026-12-10 that store was empty: the fork was made by pushing a clone,
and a push sends LFS objects only from a clone with Git LFS installed. Every
snapshot test then failed for want of its reference image (2,826 `vello_tests` cases in
each native leg, plus `vello_research_tests` and the wasm runs), and so did every `cargo test` job (joeleaver/vello-fork#21). The 498
objects `rinch-patch` names, 2 MB in all, were fetched from
`linebender/vello`'s LFS and pushed here.

So when you add or change a snapshot:

- Have Git LFS installed (`git lfs install`) before you commit it, so the PNG
  is committed as a pointer and `git push` uploads the object.
- To check that every object a branch names is on the server, fetch them in
  a fresh clone: `GIT_LFS_SKIP_SMUDGE=1 git clone -b <branch> <url> c && cd c
  && git lfs fetch origin`. It fails naming any object that is missing.
- When a merge from upstream brings new snapshots, push their objects too.
  With linebender/vello as the remote `upstream` and the merge checked out
  (`git lfs ls-files` lists the objects HEAD names): `git lfs fetch upstream
  <ref>`, then
  `git lfs ls-files -l | awk '{print $1}' | sort -u | xargs git lfs push --object-id origin`.
