---
title: Give each checkout its own cargo target directory
date: 2026-12-26
category: developer-experience
module: workspace build
problem_type: developer_experience
component: tooling
severity: high
applies_when:
  - Building or testing from more than one git worktree or clone
  - Setting CARGO_TARGET_DIR
  - Comparing tests or clippy results between two commits
symptoms:
  - A test binary lists or runs tests that are not in the checkout
  - Clippy passes on a checkout that has a warning
root_cause: config_error
tags: [cargo, target-dir, worktree, stale-binary, clippy, tests]
---

# Give each checkout its own cargo target directory

## Context

Sharing one `CARGO_TARGET_DIR` between checkouts looks like it can only cost rebuilds. It also gives wrong results: cargo can run the other checkout's binary and report success.

## Guidance

Use one target directory per checkout. Cargo's default, `target/` inside the checkout, already does this. When `CARGO_TARGET_DIR` is set, give it a different value in each checkout.

A directory that two checkouts have already shared can still hold the other one's binaries. Run `cargo clean` on it before one of them keeps using it.

## Why This Matters

Cargo gives a workspace crate the same artifact name in every checkout, and tells whether its sources changed by comparing their modification times with the last build. If checkout B's files are older than a build made from checkout A, cargo treats A's artifacts as B's. It prints `Finished` with no `Compiling` or `Checking` line for the crate, and no warning.

Measured with cargo 1.100.1 on `ferrocull-core`: after a build from a newer commit, a checkout of an older commit that shared its target directory listed the newer commit's 226 tests. With its own directory it listed its real 196. In a small test workspace, `cargo clippy -- -D warnings` passed the same way on a checkout that had a warning.

Touching a source file in B forces a rebuild there, but then A gets B's binary.
