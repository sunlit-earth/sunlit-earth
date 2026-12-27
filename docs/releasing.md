# Making a release

`X.Y.Z` is the new version. How the workflows work inside is in [testing.md](testing.md#cicd).

## What to write and review

| What | Where | When it has to be ready |
|---|---|---|
| Changelog: a section for the version, and its link at the bottom | `CHANGELOG.md` | On `main` before tagging, because CI copies the section into the release notes |
| Highlights: a few short lines, shown on the website and in the app's update window | `changes.toml` in [sunlit-earth/website](https://github.com/sunlit-earth/website) | Merged before publishing. An unpublished version is ignored, so early is fine |
| Website, if needed: features, screenshots, and the download section when a release file is added or renamed | `templates/index.html`, `content/_index.md` and `scripts/write-release-data.py` in the website repository | Merged before publishing. A merge deploys the site |
| README: the download links, which name the version, and the feature descriptions if needed | `README.md` | Pushed after publishing, because the links do not work earlier |
| Readmes that ship with the app, if installing or starting it changed | `assets/readme/*.txt` | On `main` before tagging |
| Release notes: made from the changelog, edit if needed | The draft release | Before publishing |

## The process

Steps marked "human" cannot be left to CI or an agent.

1. Merge the website changes. **Human:** review them.
2. Commit the changelog on `main`.
3. Set `version` in `Cargo.toml` to `X.Y.Z`, run `cargo update --workspace`, and commit `Cargo.toml` and `Cargo.lock` as `Release X.Y.Z`.
4. Push `main`, then tag that commit and push the tag: `git tag vX.Y.Z && git push origin vX.Y.Z`. CI builds everything and creates a draft release with all files, in about 20 minutes. Do not create the release on GitHub yourself.
5. **Human:** download the [draft releases](https://github.com/sunlit-earth/sunlit-earth/releases) and try it.
6. **Human:** review the notes and click "Publish release". CI then updates Scoop and Homebrew and rebuilds the website.
7. Push the README changes.
8. **Human:** look at <https://sunlit.earth> and check that it offers the new version.
9. Set the version to the next beta, such as `0.7.0-beta.1` after `0.6.0`.

If something is wrong with the draft, delete it, fix the problem and move the tag. Once the release is published, leave its tag and files alone and release a patch version instead, because Scoop and Homebrew have recorded the checksums.
