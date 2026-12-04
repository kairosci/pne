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

On 2026-12-04, Criterion measured these intervals on one Linux x86-64 host
after competing Cargo work had finished:

| Importers | Parser time interval | Median |
| ---: | ---: | ---: |
| 250 | 59.282–61.872 ms | 60.204 ms |
| 1,000 | 246.41–265.84 ms | 254.78 ms |
| 5,000 | 1.2372–1.3075 s | 1.2706 s |

The 1,000- and 5,000-importer medians scale close to the 5x increase in
importers. These are repeatable local measurements, not universal throughput
claims. The sample size is small and the fixture is synthetic; repeat on
representative CI hardware and real pnpm lockfiles before setting support
targets or claiming a general speedup.
