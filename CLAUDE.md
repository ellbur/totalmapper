# totalmapper

## Building and testing

Use `cargo +1.89.0` (e.g. `cargo +1.89.0 test`). The default stable toolchain
(1.82) is too old for some dependencies, which need edition 2024.

## Releasing a new version

1. Bump `version` in `Cargo.toml` and the `totalmapper` entry in `Cargo.lock`
   (check with `cargo +1.89.0 build --locked`).
2. Commit it as "Bump version to X.Y.Z".
3. Push `main`. That is all it takes: `.github/workflows/release.yml` sees
   that `Cargo.toml` changed and that there is no tag `vX.Y.Z` yet, builds
   the .deb and static tarball assets, creates the lightweight tag `vX.Y.Z`
   on the pushed commit and publishes the GitHub release. No tag push is
   needed. (Pushing a tag `vX.Y.Z` by hand still works too, but do not use
   `git push --tags`.)
4. After the release assets exist, update the package links under
   "Packages" in `README.md` to the new version, commit as "Update release
   artifact links in README", and push `main`.
