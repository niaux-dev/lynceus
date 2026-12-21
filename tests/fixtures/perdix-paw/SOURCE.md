# Perdix fixtures drawn by PAW

The same standalone Perdix plot bundles as in `../perdix`, drawn with Perdix's `paw` figure style
(real PAW 2.14/04 from CERNLIB, run in the `jeffersonlab/cernlib` Docker image), so the tests
cover PAW's look: text written in the HIGZ software font as stroked lines (no glyphs, unless a
PostScript font is chosen), clip boxes per zone of a divided picture, labels drawn twice where
plots are superimposed, inward ticks. Made with niaux-dev/perdix at commit
`1f2843ed039866f2d958e98d4ea883cd298e9633` (Perdix PR #32; merged as `ffaee89`, the same files), with Docker and Xvfb on the host:

```bash
for k in line markers hist1d scatter hist_stacked band profile ratio bar twin_y multipanel hist2d matrix pie contour; do perdix plot --kind $k --seed 3 --style paw --out tests/fixtures/perdix-paw/; done
```

Only `truth.json`, `specs/`, `mneme/` (Perdix's Mneme truth item) and
`figures/fig01.{pdf,png,kumac}` are kept (the `.kumac` is the PAW macro that drew the figure).
