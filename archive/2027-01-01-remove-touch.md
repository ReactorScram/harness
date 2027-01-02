# Remove Touch from edit tool

## Abstract

`Touch` is a no-op on existing files and provides no "create or replace" semantic. Remove it — make Append/Prepend/Truncate implicitly create the file if it doesn't exist. Simplifies the API and eliminates a confusing no-op operation.

## Open questions

- Does any existing code or prompt rely on `Touch` semantics? (check usages)
- Should `ReplaceRange` on a nonexistent file also auto-create? — **No.** It expects existing content to replace. Fail with a clear error.
- Only Append, Prepend, and Truncate auto-create.

- Add a `FindReplace` op: finds the exact string, replaces it only if there's exactly one match. Fails on 0 or 2+ matches. Prevents accidental multi-hit edits and avoids needing line numbers.
## Plan

1. Remove `Touch` variant from the edit tool's op enum.
2. In the file-write path, ensure the file exists (create empty) before applying any op.
3. Update any prompts/docs that reference `Touch`.
4. Test: verify Append/Prepend/Truncate/ReplaceRange all work on nonexistent files.
