# Disembodied Context-Usage Notification

## Open questions

- Does `final_data` come back on every response or only finished ones? If only finished, we may need to estimate from the request side.
- Should thresholds be configurable or hardcoded for now?
- Should we also warn on completion tokens (`eval_count`) or just prompt?
- Exact hook: where in the user-input path to insert before the API call.

## Goal

Keep the AI informed about its own context usage via disembodied tool messages, so it can self-regulate without the human having to watch stderr.

Currently: `dbg!(final_data.prompt_eval_count)` in `src/app.rs:113` prints to stderr.

## Plan

1. **Injection point: user-turn handler in `app.rs`.** When the user submits a turn, before appending their message, inject a disembodied tool message (if threshold crossed) into history — after the last assistant/tool message, before the new user message.

2. **Thresholds (starting with three):**
   - **50%** (8k/16k): `"[notice] Context is 50% full. No action needed yet."`
   - **75%** (12k/16k): `"[notice] Context is 75% full. Wrap up your current thought — save work to stdout or disk files."`
   - **87%** (14k/16k): `"[notice] Context is ~87% full. Tool calls will fail soon. Tell the user what you have so another session can pick it up."`

3. **Only notify on threshold crossings** — not every turn. Track last reported threshold in state; only emit when a new threshold is crossed.

4. **Source of truth:** `final_data.prompt_eval_count` from the Ollama response (already in `app.rs`).
# Disembodied Context-Usage Notification

## Open questions

- Does `final_data` come back on every response or only finished ones? If only finished, we may need to estimate from the request side.
- Should thresholds be configurable or hardcoded for now?
- Should we also warn on completion tokens (`eval_count`) or just prompt?
- Exact hook: where in the user-input path to insert before the API call.

## Goal

Keep the AI informed about its own context usage via disembodied tool messages injected into conversation history.

Currently: `dbg!(final_data.prompt_eval_count)` in `src/app.rs:113` prints to stderr. Goal: inject into history at thresholds.

## Plan

### Phase 1 — Types (sans-I/O, `src/state.rs`)

1. **Define `ContextThreshold` enum** representing the three notification levels:
   ```rust
   enum ContextThreshold {
       Half,      // 50% — informational
       ThreeQuarter, // 75% — wrap up
       NearFull,  // 87% — bail out gracefully
   }
   ```

2. **Define `ThresholdTracker` struct** that owns the "highest reported threshold" state and maps a prompt token count to the appropriate threshold (or `None`):
   ```rust
   struct ThresholdTracker {
       last_reported: Option<ContextThreshold>,
   }
   ```
   With pure methods:
   - `fn check(&mut self, prompt_tokens: u32, max_tokens: u32) -> Option<ContextThreshold>` — returns `Some(new_threshold)` if a new threshold is crossed, `None` otherwise. Advances `last_reported`.
   - `fn message(&self, threshold: &ContextThreshold) -> &str` — returns the notification string for a given threshold.

### Phase 2 — Signatures (sans-I/O)

Already covered above — the API is `ThresholdTracker::check` and `message`. No I/O types leak in.

### Phase 3 — Red tests (pure logic)

3. **Write unit tests** in `src/state.rs`:
   - (a) First call at 8k/16k returns `Some(Half)`.
   - (b) Second call at 10k/16k (still 62%) returns `None` (no new threshold).
   - (c) Call at 12k/16k returns `Some(ThreeQuarter)`.
   - (d) Call at 14k/16k returns `Some(NearFull)`.
   - (e) Call at 9k after `NearFull` returns `None` (never re-reports a lower threshold).
   - (f) `message()` returns correct human-readable strings for each threshold.

### Phase 4 — Green

4. **Implement `ThresholdTracker`** so all tests pass.

### Phase 5 — Refactor

5. Clean up — extract constants for thresholds, ensure naming is consistent, tests still green.

### Phase 6 — I/O integration (`src/app.rs`)

6. **Add `ThresholdTracker` to the app state.** Initialize on session start with the known max token count (16k).
7. **Hook into user-turn handler:** After receiving `final_data.prompt_eval_count` from a response, call `tracker.check(count, max)`. If `Some(threshold)`, format the message and inject it into history (before appending the next user message).
8. **Remove or keep `dbg!`** — probably keep it behind a debug flag for development.
9. **E2E test:** Run a long session, verify notices appear and at the right thresholds.
