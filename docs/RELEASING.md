# Making a release

A tag `v` with the version starts `.github/workflows/release.yml`. It checks the tag, runs all tests, builds the
install media and the update files for both processors, signs them and publishes the release. Installed systems
find it within a day. How an update works is in [ARCHITECTURE.md](ARCHITECTURE.md) (*Updates*).

## Once: the key

A release is signed with a key of its own. It is not the key in `build/pkg-signing.seed`, which every computer
makes for itself, and its secret half is never in the source.

1. Make it on a computer that you trust, in a shell without a history (`set +o history`):

   ```sh
   umask 077
   openssl rand -hex 32 > ~/ochre-update.key
   ```

2. Put the public half into the source. The command prints only that half:

   ```sh
   mkdir -p assets/update
   OCHRE_UPDATE_KEY=$(cat ~/ochre-update.key) cargo run -q -p ochre -- public-key > assets/update/release.pub
   ```

   Commit `assets/update/release.pub`. Every image from then on trusts the key.

3. Put the secret half into GitHub: *Settings › Secrets and variables › Actions › New repository secret*, name
   `OCHRE_UPDATE_KEY`, value the 64 digits of the file. Or `gh secret set OCHRE_UPDATE_KEY < ~/ochre-update.key`.

4. Keep a copy of the file in a safe place that is not on the network, and delete the other one. **Without the key
   no installed system can be updated any more**: everybody would have to install again.

5. In *Settings › Rules*, let only yourself create tags `v*`. Who can push a tag or change a workflow can make a
   release.

Without the secret or without the public half the workflow stops and publishes nothing.

## Each time

1. The new number goes into four places: `Cargo.toml`, `userland/Cargo.toml` and `libs/system/abi/Cargo.toml`
   (`version`), and `VERSION` in `libs/system/abi/src/lib.rs`. A test compares them.
2. Write what is new for users in `docs/releases/<version>.md`, as points below `## English` and `## ไทย`: at most
   40 in each language, up to 300 characters each. Settings shows them before the update, and
   GitHub as the text of the release. If the version before cannot read something that this one writes into
   `/home`, say so here.
3. If it cannot be installed over every older version, raise `MINIMUM` in `tools/ochre/src/release.rs`.
4. Try it: `ochre suite --only update,update-desktop`, and the rest of the suite. The cases make a higher
   number out of the build, so its last digit must not be a 9.
5. `ochre check-release v<version>` tells whether everything is there. Commit, push and wait for the CI.
6. `git tag v<version>` and `git push origin v<version>`.
7. Afterwards install it: `update check` and `admin update install` on a computer with the version before.

A version with a hyphen, such as `v0.2.0-rc.1`, is published as an early version. `update` never installs
one: it is tried with its install media. A system with an early version is offered the finished one.

By hand, with the files in `build/update`: `OCHRE_RELEASE=1 ochre build --arch all`, `ochre update --arch all`, and
`ochre sign --arch all` with `OCHRE_UPDATE_KEY` set. `ochre sign --development` uses the key of the own computer: only
systems that were built there accept the result.

## Taking a bad release away

1. On GitHub, edit the release and mark it as a *pre-release*, or delete it. The release before becomes the latest
   one again, and nobody is offered the bad one any more.
2. Who has installed it goes back with `admin update back`, in Settings › Updates, or with *Previous version* in the
   boot menu. A system never goes to an older version by itself.
3. Publish a corrected version with a **higher** number. The same number again would not reach those who have it.

## Another key

`assets/update` may hold several `.pub` files, and one valid signature is enough. To change the key, add the new
public half and make a release that is still signed with the old key. When everybody has that one, change the secret
and take the old file away.

If the key was stolen: remove the secret at once, and do the same as fast as possible. Until a system has the version
without the old key, it accepts what the thief signs, if it gets to see it.
