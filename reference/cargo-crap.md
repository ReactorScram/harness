# reference/cargo-crap.md

`cargo-crap` is a static analysis tool that measures the CRAP metric (Change Risk Anti-Pattern), based on cyclomatic complexity (CC) and test coverage. It's intended to keep AI-written programs from growing too complicated.

Functions with low CC can pass CRAP without any tests. Functions with medium CC need test coverage to pass CRAP. Functions with high CC will fail CRAP even if they're 100% covered.

"scram_harness" cannot run `cargo-crap`, but you can find recent results under `untracked/crap.md`.
