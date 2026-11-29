# Country flags

The round flags in this directory are from [HatScripts/circle-flags](https://github.com/HatScripts/circle-flags)
(`flags/` on the `gh-pages` branch at commit 379588b5da95482d6bbf10bd45644a35b0609ea6), under the MIT License in
[LICENSE.md](LICENSE.md). Only the 249 ISO 3166-1 alpha-2 country codes are kept, one `<code>.svg` each, unchanged
except for a trailing newline. Upstream links `bq` to `bq-bo.svg` and `sh` to `sh-hl.svg`; those files are kept here as
`bq.svg` and `sh.svg`. `bv`, `hm`, `sj` and `um` reuse another country's flag (see `SAME_FLAG` in `ui/src/flags.rs`),
so they have no file of their own.

The Chinese names in `ui/src/flags.rs` are CLDR 49's `zh` territory names (Unicode License), using the short form
where CLDR has one (香港, 澳门, 巴勒斯坦).
