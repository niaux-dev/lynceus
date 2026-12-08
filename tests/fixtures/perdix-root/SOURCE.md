# Perdix fixtures drawn by ROOT

The same standalone Perdix plot bundles as in `../perdix`, drawn with Perdix's `root` figure
style (real ROOT through PyROOT), so the tests cover figures without clip paths, with ticks
inside the frame and error bars cut at the frame edge. Made with niaux-dev/perdix at commit
`58200ba24ba71e4a539a89a0b0cc5dbc46fcd6c2` (needs `pip install "perdix[root]"`):

```bash
for k in line markers hist1d scatter hist_stacked band profile ratio bar twin_y multipanel; do perdix plot --kind $k --seed 3 --style root --out tests/fixtures/perdix-root/; done
```

Only `truth.json`, `specs/`, `mneme/` (Perdix's Mneme truth item, JSON when small, Parquet when
large) and `figures/fig01.{pdf,png}` are kept.
