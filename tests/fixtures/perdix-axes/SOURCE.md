# Perdix fixtures with log axes and variable bins

Standalone Perdix plot bundles whose figures have log axes, variable or log-spaced bins, drawn by
matplotlib; `../perdix-axes-root` has the same figures drawn by ROOT. Made with niaux-dev/perdix
at commit `62f4d21b5520706f3b1afea4db18c7a4b33c574e`:

```bash
for c in hist1d:200 hist1d:201 hist1d:257 hist_stacked:202 ratio:200 hist2d:245 profile:204 \
         markers:201 scatter:201 band:201 twin_y:201 multipanel:201 contour:201; do
  perdix plot --kind ${c%%:*} --seed ${c##*:} --no-catalogue --out tests/fixtures/perdix-axes/
  perdix plot --kind ${c%%:*} --seed ${c##*:} --no-catalogue --style root --out tests/fixtures/perdix-axes-root/
done
```

| figure | axes |
|---|---|
| hist1d 200 | log x, variable bins (stairs) |
| hist1d 201 | log x, log-spaced bins |
| hist1d 257 | log x, variable bins (points without x bars in matplotlib) |
| hist_stacked 202 | variable bins |
| ratio 200 | log x, variable bins |
| hist2d 245 | log x and y, variable bins on both |
| profile 204 | variable bins |
| markers, scatter, band, contour 201 | log x and y |
| twin_y 201 | log y and log second y |
| multipanel 201 | log x, log y in some panels |

Only `truth.json`, `specs/`, `mneme/` (Perdix's Mneme truth item) and `figures/fig01.{pdf,png}`
are kept. The extraction goldens are in `tests/golden/axes/`.
