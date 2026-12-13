# deadhop qc. `just check` is what CI runs.

default:
    @just --list

# rustfmt, clippy (warnings are errors), tests, then the prose gate on this repository
check:
    cargo fmt --check
    cargo clippy --all-targets --locked -- -D warnings
    cargo test --locked
    cargo run --quiet --locked -- prose

# Install qc into ~/.cargo/bin
install:
    cargo install --locked --path .
