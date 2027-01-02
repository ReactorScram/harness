# Edit tool: `ReplaceRange` off-by-one confusion

## What happened

Agent replaced lines 237–240 but expected to replace 236–239. Result: duplicate line.

## Root cause

The tool worked correctly per spec (`start_line` is 1-indexed inclusive). The agent's line-number mental model was off by one because the plan referenced "around line 236" in prose, and the agent had to manually map that to exact line boundaries.

## Proposed fix

Add an optional `expect_first_line` parameter to `ReplaceRange`. If provided, the tool verifies that `start_line` actually contains that content before applying. On mismatch, return an error showing the actual line contents.

This is similar to Aider's search/replace approach (content-matching) but preserves the precision of line-number addressing. The agent gets a safety net without losing the ability to target exact ranges.

## Impact

Low for this incident (caught immediately). But silent corruption is worse than a loud error.
- Add a unit test: replace lines 2..3 of a known file and assert exact output.
