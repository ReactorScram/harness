# `scram_harness` AGENTS.md

`scram_harness` is an LLM harness designed for small offline open-weight models like Qwen 4.
Find reference files under `reference/`.

## Commands

scram_harness does not allow LLMs to run commands at this time.

## Code style

- Sans-I/O
- Tokio async/await is I/O and should be pushed to the I/O layer at the edge. Core business logic should be sync and non-blocking
