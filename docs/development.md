# Development

```sh
make test     # unit tests and end-to-end tests with stand-in package managers
cargo run
```

Releases: pushing a `vX.Y.Z` tag that matches `VERSION` makes GitHub Actions
test and build the release binary and create a **draft** release with the
archive and its `SHA256SUMS`; nothing is public until the draft is published.
Publishing it updates `package-menu-bin` in the AUR (version and SHA-256 from
`SHA256SUMS`, regenerated `.SRCINFO`) and the copy in `packaging/`.
