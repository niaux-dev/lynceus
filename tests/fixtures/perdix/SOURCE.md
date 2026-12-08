# Perdix fixtures

Standalone Perdix plot bundles, committed so the Rust and Python tests run without Perdix.
Made with niaux-dev/perdix at commit `a970f32118e5b65e7afa5f6d3f77ed6a3bd19c8f`:

```bash
for k in line markers hist1d scatter; do perdix plot --kind $k --seed 3 --out tests/fixtures/perdix/; done
```

Each bundle: `truth.json`, `data/fig01.*` (the plotted numbers), `specs/fig01.json`,
`figures/fig01.pdf` (vector) and `figures/fig01.png`.
