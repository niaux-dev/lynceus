# Perdix fixtures

Standalone Perdix plot bundles, committed so the Rust and Python tests run without Perdix.
Made with niaux-dev/perdix at commit `a970f32118e5b65e7afa5f6d3f77ed6a3bd19c8f`:

```bash
for k in line markers hist1d scatter; do perdix plot --kind $k --seed 3 --out tests/fixtures/perdix/; done
```

`plot_hist_stacked_000003`, `plot_band_000003`, `plot_profile_000003`, `plot_ratio_000003`, `plot_bar_000003`, `plot_twin_y_000003` and `plot_multipanel_000003` were added later, with Perdix at commit
`58200ba24ba71e4a539a89a0b0cc5dbc46fcd6c2` (`perdix plot --kind <kind> --seed 3`), and `plot_hist2d_000003`, `plot_matrix_000003`, `plot_pie_000003`, `plot_contour_000003`
with Perdix at commit `54828479b2d699f6f4cfdc145f7c698f341aa15a` (Perdix PR #25; merged as `019d603`, the same files).

Each bundle: `truth.json`, `specs/fig01.json`, `mneme/fig01.mneme.*` (the plotted numbers as
Perdix's Mneme truth item, JSON when small, Parquet when large; made with Perdix at commit
`58200ba24ba71e4a539a89a0b0cc5dbc46fcd6c2`, which draws the same figures), `figures/fig01.pdf`
(vector) and `figures/fig01.png`. Perdix's own data files (`data/`) are not kept.
