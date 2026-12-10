---
name: release
description: Release a new version of the macOS app as a notarized DMG with a Sparkle update. Use when the user types /release, or asks to release, ship, publish or "выпустить" the app.
disable-model-invocation: true
---

# Release the app

A release is the tag `v<major>.<minor>.<patch>` on `main`. The tag push
starts `.github/workflows/release.yml`. It signs, notarizes and staples
the app and the DMG, then publishes the DMG and `appcast.xml` as a GitHub
release. Installed apps read `appcast.xml` and offer the update.

The user's request to release is the approval to push the tag. Release
only `main`, and only when the user asks.

Never build, install or quit the release app on this Mac. The user runs
it from `/Applications/AgentCommunicator.app`. Its data is in
`~/Library/Application Support/com.yburlabs.agent-communicator/`. Only
the release workflow builds a release app: `app:bundle` builds one only
when `DEVELOPER_ID_IDENTITY` is set. For local tests, use
`mise run app:install`. It installs the dev app
`~/Applications/AgentCommunicator Dev.app`, which never updates itself.

## Steps

1. Run `git fetch --tags origin`.
2. Check that the last `ci` run on `main` passed:
   `gh run list --branch main --workflow ci.yml -L 1`. If it failed, stop
   and fix `main` first.
3. Find the latest release: `gh release view --json tagName -q .tagName`.
4. Choose the next version. Raise the patch for fixes only. Raise the
   minor for a new feature. Raise the major only if the user asks.
5. Tag `main` and push the tag:
   `git tag v<version> origin/main`, then
   `git push origin v<version>`.
6. Find the run with `gh run list --workflow release.yml -L 1`, and wait
   for it with `gh run watch <id> --exit-status`.
7. Check the result in a new scratchpad folder:
   1. `gh release download v<version>`.
   2. `xcrun stapler validate AgentCommunicator-<version>.dmg`.
   3. `spctl -a -t open --context context:primary-signature -vv` on the
      DMG. It must say `source=Notarized Developer ID`.
   4. Check that
      `https://github.com/yburlabs/agent-communicator/releases/latest/download/appcast.xml`
      returns 200 and names the new version.
8. Give the user the release link.

## If the release fails

- If the run fails before `publish`, no release exists. Delete the tag
  with `git push origin :refs/tags/v<version>` and
  `git tag -d v<version>`. Fix the cause in a pull request, then tag again.
- Never reuse a version that has a GitHub release. Sparkle offers an update
  only for a higher `CFBundleVersion`.
- A run by hand: `gh workflow run release.yml --ref main -f version=<version>`.

## Check an update with the user

1. The user installs the old version from its DMG on the release page.
2. You release a higher version.
3. The user chooses "Check for Updates…" in the app menu or in the right-click
   menu of the button. Sparkle offers the new version and installs it.

## What the release needs

- Repository secrets: `DEVELOPER_ID_P12_BASE64`,
  `DEVELOPER_ID_P12_PASSWORD`, `DEVELOPER_ID_IDENTITY`,
  `APPSTORE_API_KEY_P8_BASE64`, `APPSTORE_API_KEY_ID`,
  `APPSTORE_API_ISSUER_ID` and `SPARKLE_ED_PRIVATE_KEY`.
- The Sparkle private key is also in the user's login Keychain. The signing
  files are in `~/Documents/AgentCommunicator-signing/`. Never print or
  copy a secret.
- If a secret expires or is lost, the user makes a new one. Give the user
  the commands, and let the user run them.
