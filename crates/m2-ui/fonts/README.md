# The interface's own font

`NotoSans-Regular.ttf` is the font openm2 ships: a browser's page sees no system fonts, so a page's interface draws all its text with it, and the desktop falls back to it when none of the skin's families is installed (`docs/specs/ui.md`, "Text"). `m2_ui::text::BUILT_IN_FONT` builds it into the programs.

- **What:** Noto Sans Regular, version 2.015, hinted TrueType; Latin, Greek and Cyrillic. Unmodified.
- **By:** the Noto Project Authors.
- **From:** the Noto project's release `NotoSans-v2.015` of <https://github.com/notofonts/latin-greek-cyrillic>, as its site publishes the built file: `fonts/NotoSans/hinted/ttf/NotoSans-Regular.ttf` of <https://github.com/notofonts/notofonts.github.io> at commit `28b15b4b43b7bed62b5cf6e6b0b5ff5846270535`.
- **SHA-256:** `478c558ea716033cd60c03438f628dfa75694dcf6b5f6d505a2f05fd2b4f3823`.
- **Licence:** the SIL Open Font License 1.1, in `OFL.txt` (from the same release, with Unix line ends), with no reserved font name. It is not the code's licence: the font may be used, shipped and changed under the OFL's terms, and never sold by itself. `just notices` puts it into the release's third-party notices.

`just no-assets` lets font files through in this folder only. Another font, or another version of this one, comes from its project's own release, with this file updated to match.
