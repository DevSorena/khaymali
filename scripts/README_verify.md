# Offline checks (no Rust toolchain needed)

These do not replace `cargo test`; they exist because several passes of this project were written without a compiler.

- `check_balance.py src/*.rs`: brace/paren/bracket balance, aware of strings, raw strings, chars and comments.
- `check_xrefs.py`: every `crate::module::item` used by the v0.35 files exists and is `pub`.
- `check_logic_ports.py`: Python ports of Mayfly, Prism, Ladder, the WFQ scheduler, Hydra's scheduler/quarantine and the Cartographer probe planner, replaying the Rust unit-test scenarios with the same numbers. If you change an algorithm or a test expectation in Rust, change the port too.
