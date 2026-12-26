# Swarm operating model

## Required model assignments

- Implementation: `river/deepseek-ai/DeepSeek-V4.1-Flash-1214`, **high effort**, **1,000,000-token context**.
- Independent review: `river/moonshotai/Kimi-K3.1-Pro`, **max effort**, **1,000,000-token context**, reviewer role, read-only scope.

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

A module is accepted only when its targeted tests and fixtures pass, its ownership boundary is respected and a Kimi review finds no blocker/high correctness issue. Reviews alone do not prove implementation completeness, and passing microbenchmarks do not prove end-to-end behavior.

The parent records milestones per accepted gate rather than per agent or generated file. Use asynchronous completions for long jobs; do not self-match a polling shell's command line when checking processes.
