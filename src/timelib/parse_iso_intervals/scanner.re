//! The `timelib_strtointerval()` scanner (port of `scan()` in `PHPSRC/ext/date/lib/parse_iso_intervals.re`).
//!
//! GENERATED from `scanner.re` by re2rust 4.1 and `scanner_tables.py` (see `gen_iso_scanner_re.py` and
//! `regen_scanner.sh`, all in `tools/timelib/`); do not edit by hand. The regular-expression definitions and rules
//! are verbatim from timelib 2022.17, and re2rust's state machine is the tables below; the actions are line-by-line
//! Rust translations of the C actions, calling the helpers in `parse_iso_intervals/mod.rs`.

use super::*;

/// `TIMELIB_INIT`: remember where the token ends and take a NUL-terminated copy of it.
macro_rules! init {
    ($s:ident, $cursor:ident, $str:ident, $ptr:ident) => {
        $s.cur = $cursor;
        let $str = $s.token();
        #[allow(unused_mut)]
        let mut $ptr: usize = 0;
    };
}

/// Port of `scan()` (PHPSRC/ext/date/lib/parse_iso_intervals.re): scans one token and applies its action.
/// Returns the token class, or `EOI` at the end of the input.
#[allow(unused_assignments, unused_variables, unused_mut, unreachable_code, clippy::all, clippy::pedantic)]
pub(crate) fn scan(s: &mut Scanner) -> i32 {
    let mut cursor = s.cur;
    let mut marker: usize = 0;

    'std: loop {
        s.tok = Some(cursor);
/*!re2c

/* */
any = [\000-\377];
number = [0-9]+;

hour24lz = [01][0-9] | "2"[0-4];
minutelz = [0-5][0-9];
monthlz = "0" [1-9] | "1" [0-2];
monthlzz = "0" [0-9] | "1" [0-2];
daylz   = "0" [1-9] | [1-2][0-9] | "3" [01];
daylzz  = "0" [0-9] | [1-2][0-9] | "3" [01];
secondlz = minutelz;
year4 = [0-9]{4};
weekofyear = "0"[1-9] | [1-4][0-9] | "5"[0-3];

space = [ \t]+;
datetimebasic  = year4 monthlz daylz "T" hour24lz minutelz secondlz "Z";
datetimeextended  = year4 "-" monthlz "-" daylz "T" hour24lz ':' minutelz ':' secondlz "Z";
period   = "P" (number "Y")? (number "M")? (number "W")? (number "D")? ("T" (number "H")? (number "M")? (number "S")?)?;
combinedrep = "P" year4 "-" monthlzz "-" daylzz "T" hour24lz ':' minutelz ':' secondlz;

recurrences = "R" number;

isoweekday       = year4 "-"? "W" weekofyear "-"? [0-7];
isoweek          = year4 "-"? "W" weekofyear;

*/

/*!re2c
	re2c:api = custom;
	re2c:define:YYCTYPE = u8;
	re2c:define:YYPEEK = "s.str[cursor]";
	re2c:define:YYSKIP = "cursor = cursor.wrapping_add(1);";
	re2c:define:YYBACKUP = "marker = cursor;";
	re2c:define:YYRESTORE = "cursor = marker;";
	re2c:define:YYLESSTHAN = "s.lim.wrapping_sub(cursor) < @@{len}";
	re2c:define:YYFILL = "return EOI;";
	re2c:yyfill:parameter = 0;
	re2c:unsafe = 0;

	/* so that vim highlights correctly */
	recurrences
	{
		init!(s, cursor, str, ptr);
		ptr += 1;
		// `int` = `timelib_ull`: truncation.
		s.recurrences = get_unsigned_nr(&str, &mut ptr, 9) as i32;
		s.have_recurrences = true;
		return TIMELIB_PERIOD;
	}

	datetimebasic| datetimeextended
	{
		let current_is_end = if s.have_date || s.have_period {
			s.have_end_date = true;
			true
		} else {
			s.have_begin_date = true;
			false
		};
		init!(s, cursor, str, ptr);
		let y = get_nr(&str, &mut ptr, 4);
		let m = get_nr(&str, &mut ptr, 2);
		let d = get_nr(&str, &mut ptr, 2);
		let h = get_nr(&str, &mut ptr, 2);
		let i = get_nr(&str, &mut ptr, 2);
		let sec = get_nr(&str, &mut ptr, 2);
		let current = if current_is_end { &mut s.end } else { &mut s.begin };
		current.y = y;
		current.m = m;
		current.d = d;
		current.h = h;
		current.i = i;
		current.s = sec;
		s.have_date = true;
		return TIMELIB_ISO_DATE;
	}

	period
	{
		let mut in_time = false;
		init!(s, cursor, str, ptr);
		ptr += 1;
		loop {
			if at(&str, ptr) == b'T' {
				in_time = true;
				ptr += 1;
			}
			if at(&str, ptr) == 0 {
				s.add_error("Missing expected time part");
				break;
			}

			// `timelib_sll` = `timelib_ull`: two's complement reinterpretation.
			let nr = get_unsigned_nr(&str, &mut ptr, 12) as i64;
			match at(&str, ptr) {
				b'Y' => s.period.y = nr,
				b'W' => s.period.d = s.period.d.wrapping_add(nr.wrapping_mul(7)),
				b'D' => s.period.d = s.period.d.wrapping_add(nr),
				b'H' => s.period.h = nr,
				b'S' => s.period.s = nr,
				b'M' => {
					if in_time {
						s.period.i = nr;
					} else {
						s.period.m = nr;
					}
				}
				_ => s.add_error("Undefined period specifier"),
			}
			ptr += 1;
			if !(s.errors.error_count() == 0 && at(&str, ptr) != 0) {
				break;
			}
		}
		s.have_period = true;
		return TIMELIB_PERIOD;
	}

	combinedrep
	{
		init!(s, cursor, str, ptr);
		s.period.y = get_unsigned_nr(&str, &mut ptr, 4) as i64;
		ptr += 1;
		s.period.m = get_unsigned_nr(&str, &mut ptr, 2) as i64;
		ptr += 1;
		s.period.d = get_unsigned_nr(&str, &mut ptr, 2) as i64;
		ptr += 1;
		s.period.h = get_unsigned_nr(&str, &mut ptr, 2) as i64;
		ptr += 1;
		s.period.i = get_unsigned_nr(&str, &mut ptr, 2) as i64;
		ptr += 1;
		s.period.s = get_unsigned_nr(&str, &mut ptr, 2) as i64;
		s.have_period = true;
		return TIMELIB_PERIOD;
	}

	[ .,\t/]
	{
		continue 'std;
	}

	"\000"|"\n"
	{
		continue 'std;
	}

	any
	{
		s.add_error("Unexpected character");
		continue 'std;
	}
*/

    }
}

/*!max:re2c
	format = "/// `YYMAXFILL`: NUL padding appended to the input.\npub(crate) const YYMAXFILL: usize = @@;\n";
*/
