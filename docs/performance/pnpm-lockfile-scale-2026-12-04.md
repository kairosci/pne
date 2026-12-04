# pnpm lockfile scale baseline

The generated fixture contains 20 dependency edges per importer and 256 shared
package records. The benchmark measures `LockfileGraph::parse` only. It does not
measure pnpm install, package extraction, or the JavaScript runtime. Run it with:

```sh
cargo bench -p lockfile --bench monorepo_scale --offline -- \
  --sample-size 10 --measurement-time 1 --warm-up-time 1
```

The parser's previous default YAML node budget rejected the 5,000-importer
fixture at node 250,001. Input-size-scaled node and event budgets, with hard
caps of 2 million nodes and 4 million events, allow the fixture to parse while
leaving depth, alias, scalar-size, and input-size limits enabled.

On 2026-12-04, Criterion measured these intervals on one Linux x86-64 host:

| Importers | Parser time interval | Median |
| ---: | ---: | ---: |
| 250 | 128.85–247.30 ms | 182.14 ms |
| 1,000 | 874.93 ms–1.1807 s | 1.0249 s |
| 5,000 | 2.8227–5.2237 s | 3.8853 s |

These samples were collected while another pnpm checkout was compiling and
running Rust work. Criterion flagged a possible regression at 1,000 importers;
the host was contended, so these numbers are a functional scale baseline, not a
clean performance comparison. Repeat on an idle, representative CI host before
using them to set a support target or claim a speedup.
