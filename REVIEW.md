# Review

@CODING_STANDARDS.md

How code review behaves in this repository. The rules every change is checked against are in `CODING_STANDARDS.md`, included above.

## What not to flag

- **An `expect()` on a broken invariant.** The project crashes on invariant violations by design (see "Defensive programming" in the standards). Do not suggest turning such an `expect()` into a returned error or a fallback. Flag an `expect()` only when its `None` or `Err` can happen at runtime from I/O, user input or external data.
- **Behavior that predates the change.** When a finding concerns code or behavior the change does not touch, say that it predates the branch and suggest a follow-up issue, rather than asking for it in this pull request.

## What a finding needs

- **UI findings name the event sequence that triggers them.** iced's event order is easy to assume wrong: findings about the grid built on an assumed order (which event arrives first, which paths reach a handler, whether a wrapper sees an event) were refuted by checks in the running app. A finding about UI behavior states the sequence of events, as iced delivers them in the app, that leads to the defect, or says that it could not confirm one.
- **Intended behavior is checked before it is called a bug.** Check the behavior against [`CONCEPTS.md`](CONCEPTS.md), the decisions in [`docs/solutions/`](docs/solutions/) and the pull request description first: several grid behaviors that read as defects (a date header counting as part of its row, a hover preview kept through a re-anchor) are deliberate.
