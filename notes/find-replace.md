# FindReplace op

## Abstract

A new edit op that takes `(find: String, replace: String)`, matches exactly once, and replaces. Fails on 0 or 2+ matches. No line numbers needed.

## Open questions

- Literal match or regex? (literal for now, simpler and safer)

## Plan

1. **Types:** Define `FindReplaceOp { find, replace }` in the op enum.
2. **Pure logic:** Implement `fn apply_find_replace(content: &str, find: &str, replace: &str) -> Result<String>` — returns error if find count != 1.
3. **Red tests:** 0 matches fails, 1 match succeeds, 2+ matches fails.
4. **Green:** Implement until tests pass.
5. **I/O wiring:** Handle in the file-write path.
