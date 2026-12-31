# What the till asks of a small PC, 2026-12-31

`cargo xtask footprint` on a Linux build machine (4 virtual cores), the release build, a shop of 5,000
products and a day of 500 sales by scanner and keys, drawn without a graphics card. Every sale was
recorded. It is the version after both audits; [the day before](2026-12-30-footprint.md) it was the same.

| What | Measured | At most |
|---|---|---|
| Start, until the window is there | 0.5 s | 5 s |
| Memory, the most | 188.9 MB | 300 MB |
| Memory, more after 500 sales than after 50 | 10.0 MB | 30 MB |
| Processor while nobody does anything | 0.1 % | 1 % |

Memory during the day:
- after 50 sales: 179 MB
- after 100 sales: 184 MB
- after 150 sales: 186 MB
- after 200 sales: 188 MB
- after 250 sales: 188 MB
- after 300 sales: 188 MB
- after 350 sales: 188 MB
- after 400 sales: 189 MB
- after 450 sales: 189 MB
- after 500 sales: 189 MB

Memory levels off after about 200 sales. Not measured here: Windows, which draws with the graphics card,
and an old PC of the kind shops have.

## After the third audit

The same day of sales with backups to several places, the recovery sheet, the drives and several tills in
one shop built in (this till is alone):

| What | Measured | At most |
|---|---|---|
| Start, until the window is there | 0.4 s | 5 s |
| Memory, the most | 205.7 MB | 300 MB |
| Memory, more after 500 sales than after 50 | 11.4 MB | 30 MB |
| Processor while nobody does anything | 0.1 % | 1 % |
