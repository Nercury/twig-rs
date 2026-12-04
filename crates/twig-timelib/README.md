# twig-timelib

A pure-Rust port of timelib 2022.17, the date library of PHP 8.5.13's `ext/date`: the `strtotime()` parser,
`parse_from_format()` (`DateTime::createFromFormat()`), ISO 8601 durations and periods, relative arithmetic such as `+1
month` and `last day of next month`, intervals, and time zones with PHP's embedded timezonedb 2026.6. Each function
mirrors a timelib function, keeping its algorithm and messages; the scanners are generated from timelib's re2c sources.
Results are checked against PHP and against the C library.

It is part of [twig-rs](https://github.com/Nercury/twig-rs), which renders templates exactly like Twig 3.31.1 on PHP
8.5.13. [`twig-date`](https://crates.io/crates/twig-date) builds PHP's `DateTime` classes on it for the `date` and
`date_modify` filters and the `date` function of the [`twig`](https://crates.io/crates/twig) crate.

The example computes `new DateTime('2021-01-31 +1 month')` the way `php_date_initialize()` does.

```rust
use twig_timelib::parse_date::strtotime;
use twig_timelib::types::{NO_CLONE, ZONETYPE_ID};
use twig_timelib::{Time, TzCache, TzDb};

fn main() {
    let cache = TzCache::builtin();
    let (mut time, errors) =
        strtotime(b"2021-01-31 +1 month", cache.tzdb(), &mut |name: &str, _: &TzDb| cache.get(name));
    assert_eq!(errors.error_count(), 0);

    let utc = cache.get("UTC").unwrap();
    let mut now = Time::new();
    now.zone_type = ZONETYPE_ID;
    now.tz_info = Some(utc.clone());
    now.unixtime2local(1_700_000_000);

    time.fill_holes(&now, NO_CLONE);
    time.update_ts(Some(&utc));
    time.update_from_sse();
    // January 31 plus one month is "February 31", which overflows into March
    assert_eq!((time.y, time.m, time.d), (2021, 3, 3));
}
```

The [API documentation](https://docs.rs/twig-timelib) maps each module to its timelib source file.

## Licence

`MIT`, like timelib (Derick Rethans, MongoDB, Inc.); the crate's `LICENSE-timelib` file holds the text. The zone data
comes from the IANA tz database (public domain).
