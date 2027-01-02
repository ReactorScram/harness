# The `edit_lines` schema issue (blocked on debug-flag)

**Symptom:** `edit_lines` intermittently rejects a call with:

```
unknown field `path`, expected `content`
```

...even when `path` is supplied correctly at the top level alongside a single-item `ops` array.

**What made it look non-deterministic:** it wasn't purely schema-related. Sequence:

1. First call with `path` + one `ops` item → **failed** (`unknown field path`)
2. Retry with `path` + **two** `ops` items → **failed**
3. Retry with `path` + two `ops` items, different split → **failed**
4. Later calls, same shape → **succeeded** repeatedly

So the same field shape both failed and succeeded within one session. I never found a rule governing it.

**My hypothesis (untested):** the error names `content` as the *expected* field, which suggests a validator that inspects the `ops` discriminant and then validates fields against a narrow per-op schema — reporting the mismatch against the wrong level. `path` is required at top level per the schema; the error implies it was being checked as though it belonged inside an op. Likely a harness-side schema-resolution bug, not user error.

**Workarounds that worked:**
- Retry the identical call — succeeded on attempt 2
- Splitting content across multiple `ops` items made no difference, so don't bother varying that

**Note for whoever picks this up:** `Touch` succeeded first try and created `notes/` as a side effect, despite the tool description saying it cannot create directories. Worth confirming whether that's intended.

(Human note: I created that dir and file manually. Just a coincidence.)

**Not verified:** whether this correlates with call size, op count, or content — I don't have enough samples. If you can reproduce it, a minimal repro is: call `edit_lines` with a top-level `path` string, a relative path, and one `Append` op.
