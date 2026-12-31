# UniversalCheats

- Read `PROJECT_CONTEXT.md` first.
- Before every instruction that changes or uses this project, in this order:
  1. Run `python3 files/check.py`. It lists new versions of the files of other
     projects (lines with `!`).
  2. Update each of them without asking, as described in `PROJECT_CONTEXT.md`,
     and test it. If the test fails, go back to our copy and tell the user why.
     If a server does not answer (`?`), keep our copy and go on.
  3. Do the work that was asked. Name the updates in the final summary.
- Such an update does not include a commit, push or release. Uploading new files
  to a `files-N` release also needs the user's word.
- Never make the app or its build depend on another server. Keep a copy instead,
  as described under "Files of other projects" in `PROJECT_CONTEXT.md`.
