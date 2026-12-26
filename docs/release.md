# Making a release

[release-please](https://github.com/googleapis/release-please) keeps a pull request open with the
next version and its notes. Merging it starts the release:

1. It tags the version and makes a draft release.
2. GitHub builds the tarball, the `.deb` and the `.rpm` for x86_64 and aarch64, checks them and
   attaches them to the draft, with `packaging/install.sh`. `samuelba.dev/otonari/install.sh` leads
   to the copy in the latest release.
3. GitHub builds the server's image for both processors, stops if it has a serious known
   vulnerability that has a fix, and publishes it. The image is public before the rest of the
   release is.
4. The maintainer signs and publishes the draft:

   ```sh
   scripts/sign-release.sh v0.1.0
   ```

When a build fails, use “Re-run failed jobs”. “Re-run all jobs” skips the builds, because the
release exists already. When the run says that the release is for another commit, delete the draft
and its tag, and let the next version take its place.

## Once, before the first release

- Make the repository public. GitHub does not confirm where files of a private one were built, and
  the release stops there.
- Make the signing key. Keep the secret half and its password to yourself, with a backup, and commit
  the public half:

  ```sh
  mkdir -p ~/.minisign
  minisign -G -E -p packaging/minisign.pub -s ~/.minisign/otonari.key
  ```

  Leave out `-E` with a minisign older than version 2.

- Allow GitHub Actions to create pull requests, in the repository's settings under Actions →
  General.
- Optional: add a fine-grained token as the secret `RELEASE_PLEASE_TOKEN`, with write access to
  contents and pull requests. Without it, CI does not run on the release pull request.
- After the first image is published, make the package `otonari` public in its settings on GitHub.
  New packages are private.

## What updates rely on

An Otonari that updates itself takes these from the latest release, so later versions have to keep
them:

- `SHA256SUMS`, signed with the key in `packaging/minisign.pub` and the comment `otonari <version>`.
  Every Otonari has the key inside. One with a new key cannot be reached from an older one.
- `install.sh`, which reads `OTONARI_VERSION` and `OTONARI_SHA256` and takes `--force`.
- The names of the tarballs.

## Trying the packages

```sh
cargo install --locked cargo-deb cargo-generate-rpm
scripts/package.sh                 # into dist/
scripts/check-packages.sh dist
```

A build on a newer distribution than Ubuntu 22.04 fails the check, because it needs a newer glibc.
The workflow Dist can also be started by hand on GitHub, and keeps its files for a while.

`scripts/test-install.sh` tests the installer with a made-up release.

`scripts/screenshots.sh` draws the pictures in `docs/screenshots` again.
