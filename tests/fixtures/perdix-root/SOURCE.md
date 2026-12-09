# Perdix fixtures drawn by ROOT

The same standalone Perdix plot bundles as in `../perdix`, drawn with Perdix's `root` figure
style (real ROOT through PyROOT), so the tests cover figures without clip paths, with ticks
inside the frame and error bars cut at the frame edge. Made with niaux-dev/perdix at commit
`58200ba24ba71e4a539a89a0b0cc5dbc46fcd6c2` (needs `pip install "perdix[root]"`):

```bash
for k in line markers hist1d scatter hist_stacked band profile ratio bar twin_y multipanel; do perdix plot --kind $k --seed 3 --style root --out tests/fixtures/perdix-root/; done
```

`plot_hist2d_000003`, `plot_matrix_000003`, `plot_pie_000003` and `plot_contour_000003` were added later, with Perdix at commit
`54828479b2d699f6f4cfdc145f7c698f341aa15a` (Perdix PR #25; merged as `019d603`, the same files) (the first that draws every hist2d seed with ROOT).

Only `truth.json`, `specs/`, `mneme/` (Perdix's Mneme truth item, JSON when small, Parquet when
large) and `figures/fig01.{pdf,png}` are kept.
