# Repository guidelines

## Settings discovery

- Every user-facing preference and project setting must be discoverable through Options > Search settings, including controls introduced in context menus, panels, and popouts.
- Register the control in the shared Preferences or Project Settings rows in `crates/daw-ui/src/views/prefs.rs`. Reuse the same commands, validation, and persistence as the original control. Allow inline changes wherever possible. Keep app preferences separate from project edits.
- Search labels, groups, menu choices, and useful aliases. Never index secrets or typed field values.
- Update the exhaustive settings coverage test and test the actual search interaction. Only exclude stored history, geometry, or user content that has no setting to adjust. Document new exclusions.

## Windows releases

After every successful Windows release build, keep the verified executable in `target\release\daw.exe` and copy it to `Z:\Releases\daw.exe`, replacing the previous executable. Leave other files untouched. Verify that both copies have the same SHA-256 hash. If the share is unavailable or the copy fails, keep the local release and report the failure.

## Commits

Keep commit messages focused on the change. Preserve human credits. Omit assistant attribution, generated-by lines, assistant co-author trailers, and session identifiers or links.
