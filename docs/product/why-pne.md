# Why PNE

PNE exists to give internal JavaScript tooling a runtime and package workflow
that its maintainers can shape around their own reliability, compatibility, and
performance requirements.

Node.js is a capable foundation and remains important for compatibility, but
maintainers have experienced its startup and tooling costs as a drag on frequent
developer and CI workflows. Bun offers an appealing speed-focused alternative;
the PNE maintainers have also encountered stability concerns in their own use.
Those observations explain the project, but they are not universal claims about
either runtime.

PNE takes a different ownership path: Rust owns the runtime policy, CLI,
package metadata, lockfile graph, workspace behavior, and install safety, while
V8 provides JavaScript execution. This lets PNE target the internal workflows
that matter to its users without claiming that a new runtime should replace
Node.js or pnpm everywhere.

The first demanding integration target is large pnpm monorepos. PNE should
respect pnpm importer boundaries, workspace links, and lockfile resolution;
stay light to install and operate; and make failures deterministic and
diagnosable. Compatibility with pnpm is a product requirement, not a reason to
reimplement its package manager.

Performance is a hypothesis to measure. On the documented Linux x86_64 host,
the initial PNE release binary was slower than Bun 1.4.5 in every measured
startup and JavaScript workload. PNE's reason to exist is therefore not a
current speed win. It is to build a maintainable, monorepo-aware runtime whose
reliability and performance can be improved against repeatable workloads,
without hiding compatibility or stability tradeoffs.

Success means that real internal workflows become measurably faster or more
predictable while preserving the behaviors teams depend on. If PNE cannot
demonstrate that with representative pnpm workspaces, it has not met its
purpose.
