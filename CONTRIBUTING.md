# Contributing

[← Back to the README](README.md)

This guide describes how changes are made in this repository. It is written for **LLM agents** (Claude Code, Codex, Copilot, …) working on behalf of a contributor, and applies to humans just as well. Several people and agents work in parallel – following these steps avoids duplicate work and lost changes.

## Workflow in short

1. **Look at the issues first.**
2. **Claim** the issue before you start.
3. **Branch** from the latest `main`.
4. **Fix, test, verify.**
5. **Comment** on the issue what you did.
6. **Merge and push** only when your human asks for it.

## 1. Look at the issues first

Before you investigate or change anything, check whether the work is already known or in progress:

```sh
gh issue list --state open
gh issue view <number> --comments
git fetch --all --prune && git branch -r      # open branches: <issue>-<short-description>
```

- An issue that is **assigned** to someone else is taken – do not work on it. Ask in a comment if you think you can help.
- A branch named after an issue means someone is working on it, even if the issue is not assigned.
- If there is **no issue** for your problem, create one first (problem, steps to reproduce, cause if known). Check for duplicates before. Additions to an existing issue go into a comment, not a new issue.

## 2. Claim the issue

Assign the issue to yourself (or to the account you work for) **before** you write code – as the very first step, even before reading the code:

```sh
gh issue edit <number> --add-assignee <login>
```

Only claim what you actually start now. If you stop working on it, remove the assignment and leave a comment with what you found.

## 3. Branch from the latest `main`

Others merge and push to `main` directly, so always start from the current state:

```sh
git fetch origin
git switch main && git merge --ff-only origin/main
git switch -c <issue>-<short-description>     # e.g. 12-fix-reconnect-after-sleep
```

One branch per issue. Keep the change focused on that issue; unrelated findings become new issues.

## 4. Fix, test, verify

Only Docker is needed: `./dev.sh` runs a command in the toolchain container, so nothing has to be installed on your machine. Details in [Development](docs/development.md).

- **Commits:** in English, a short sentence that says what the change does (like the existing history, e.g. `Keep a log file next to the settings`), and `refs #<issue>` at the end of the body. Explain the *why* in the body.
- **Docs** (README, `docs/`) and **`CHANGELOG.md`** are updated in the same commit as the code they describe. When the user interface changes, renew the affected screenshots in `docs/images/` in the same commit (dark theme, no private data in them).
- **Tests:** add or adjust a test for the change, then run the tests and Clippy:

  ```sh
  ./dev.sh cargo test --workspace
  ./dev.sh cargo clippy --workspace --all-targets -- -D warnings
  ```

  `crates/core/tests/end_to_end.rs` runs real clients against a real server over localhost.
- **Protocol:** older clients and servers must keep working. A new message goes to the **end** of its enum in `crates/proto` and raises `PROTOCOL`; released messages never change. See [How the protocol works](docs/protocol.md).
- **Verify the behaviour**, not just the build: reproduce the problem first, then check the fix with a real server and client (`./build-windows.sh` / `./build-linux.sh`, `./start-server.sh` for a local server in Docker). Remove test data you created.
- A fix is only done when it is verified. Say what was verified and what was not (e.g. "tested on Linux, not on Windows").

## 5. Comment on the issue

When the work is done, write a comment on the issue that says **what you did**:

- what was changed and why (cause of the problem),
- the branch and/or commits,
- how it was verified (tests, real client and server) and what was not verified.

Close the issue once the change is merged into `main`.

## 6. Merge and push only when asked

- Agents push, merge, close issues or post comments **only when their human asks for it**. Show public texts (issues, comments, pull request descriptions) to your human before posting them.
- Before pushing `main`, fetch and merge the current remote `main` again – it may have moved while you worked.
- Never rewrite published history (`push --force` on shared branches).
- **Releases** are made by the maintainer only: `build-release.sh` signs the update with a key that is not in the repository, and every published release reaches all running clients.

## Security issues

**Do not report vulnerabilities in public issues, comments or commits.** Use a private [GitHub security advisory](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/creating-a-repository-security-advisory) on this repository instead; fixes are developed in its temporary private fork and published together with the advisory.
