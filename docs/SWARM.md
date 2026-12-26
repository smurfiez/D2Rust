# Swarm operating model

## Required model assignments

- Decision-making/integration: `river/moonshotai/Kimi-K3.1-Pro`, max effort, 1,000,000-token context.
- Implementation: `river/deepseek-ai/DeepSeek-V4.1-Flash-1214`, **high effort**, **1,000,000-token context**.
- Independent reviews: BOTH Kimi and DeepSeek, each at **max effort** and **1,000,000-token context**. Each reviewer is a separate read-only worker and catches a different class of issues. Do not count a lane accepted until both reviews pass.

Do not silently replace models or reduce their configured effort/context. Check quotas before large waves.

## Gates for fan-out

- Gate 0: integration-led plus read-only research lanes.
- Gates 1–2: approximately 6–12 disjoint implementation lanes, each independently reviewed.
- Gate 3: up to 24–48 concurrent writers where ownership permits, after the playable slice proves the workflow.
- Later gates: fan out by independent screens/platforms/features rather than increasing edits to common files.

Every writer uses a separate worktree and branch. Reviewers do not edit worker branches. Workers never merge another worker's output. The integration parent owns accepted integration and plan progress.

## Task packet

Each worker receives:

- Goal and reference evidence
- Exclusive write paths and read-only roots
- Dependencies, interfaces and deterministic ordering rules
- Expected typed behavior and semantic scenarios
- Required implementation, tests and report
- Asset/redistribution restrictions
- Exact validation commands
- Instruction to fail explicitly for unsupported cases and never guess mechanics

## Acceptance

Every independent review uses max effort. Keep decision-making with Kimi; do not ask DeepSeek to make final product decisions.

Both independent reviews must have no blocker/high correctness issue for acceptance. Review evidence alone does not prove implementation completeness, and passing microbenchmarks do not prove end-to-end behavior.

The parent records milestones per accepted gate rather than per agent or generated file. Use asynchronous completions for long jobs; do not self-match a polling shell's command line when checking processes.
