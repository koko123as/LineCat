//! CIDR arithmetic for the VPN's route list. FlClash: lib/common/cidr.dart (`subtractCidrs`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Inclusive first and last address of a block, IPv4 held in the low 32 bits.
type Range = (u128, u128);

const FAMILIES: [u32; 2] = [32, 128];

/// The addresses of [include] that [exclude] leaves, as the fewest CIDR blocks that cover them,
/// IPv4 first. With [whole_when_empty], a family [include] names no block of counts as its whole
/// address space. Entries that do not parse are ignored.
pub fn subtract(include: &[String], exclude: &[String], whole_when_empty: bool) -> Vec<String> {
    let included = parse_all(include);
    let excluded = parse_all(exclude);
    let mut out = Vec::new();
    for (family, bits) in FAMILIES.into_iter().enumerate() {
        let mut ranges = included[family].clone();
        if ranges.is_empty() && whole_when_empty {
            ranges.push((0, last_of(bits)));
        }
        let left = cut(&merge(ranges), &merge(excluded[family].clone()));
        for range in left {
            to_cidrs(bits, range, &mut out);
        }
    }
    out
}

fn last_of(bits: u32) -> u128 {
    if bits == 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

fn parse_all(cidrs: &[String]) -> [Vec<Range>; 2] {
    let mut ranges = [Vec::new(), Vec::new()];
    for (family, range) in cidrs.iter().filter_map(|c| parse(c)) {
        ranges[family].push(range);
    }
    ranges
}

fn parse(cidr: &str) -> Option<(usize, Range)> {
    let (address, prefix) = cidr.split_once('/')?;
    let prefix: u32 = prefix.trim().parse().ok()?;
    let (family, bits, value) = match address.trim().parse::<IpAddr>().ok()? {
        IpAddr::V4(a) => (0, 32, u128::from(u32::from(a))),
        IpAddr::V6(a) => (1, 128, u128::from(a)),
    };
    if prefix > bits {
        return None;
    }
    let host = last_of(bits - prefix);
    let start = value & !host;
    Some((family, (start, start | host)))
}

fn merge(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_by_key(|r| r.0);
    let mut merged: Vec<Range> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.0 <= last.1.saturating_add(1) => last.1 = last.1.max(range.1),
            _ => merged.push(range),
        }
    }
    merged
}

/// Both lists merged: sorted, disjoint and not adjacent.
fn cut(included: &[Range], excluded: &[Range]) -> Vec<Range> {
    let mut out = Vec::new();
    let mut next = 0;
    for &(start, end) in included {
        while next < excluded.len() && excluded[next].1 < start {
            next += 1;
        }
        let mut cursor = Some(start);
        for &(cut_start, cut_end) in &excluded[next..] {
            let Some(at) = cursor else { break };
            if cut_start > end {
                break;
            }
            if cut_start > at {
                out.push((at, cut_start - 1));
            }
            cursor = cut_end.checked_add(1).filter(|n| *n <= end);
        }
        if let Some(at) = cursor {
            out.push((at, end));
        }
    }
    out
}

fn to_cidrs(bits: u32, (mut start, end): Range, out: &mut Vec<String>) {
    loop {
        let aligned = if start == 0 {
            bits
        } else {
            start.trailing_zeros()
        };
        let span = end - start;
        let fits = if span == u128::MAX {
            128
        } else {
            127 - (span + 1).leading_zeros()
        };
        let host = aligned.min(fits);
        out.push(format!("{}/{}", format(bits, start), bits - host));
        if host == 128 {
            return;
        }
        match start.checked_add(1u128 << host) {
            Some(n) if n <= end => start = n,
            _ => return,
        }
    }
}

fn format(bits: u32, value: u128) -> String {
    if bits == 32 {
        Ipv4Addr::from(value as u32).to_string()
    } else {
        Ipv6Addr::from(value).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    #[test]
    fn an_excluded_block_is_cut_out_of_the_route() {
        assert_eq!(
            subtract(&s(&["0.0.0.0/0"]), &s(&["10.0.0.0/8"]), false),
            s(&[
                "0.0.0.0/5",
                "8.0.0.0/7",
                "11.0.0.0/8",
                "12.0.0.0/6",
                "16.0.0.0/4",
                "32.0.0.0/3",
                "64.0.0.0/2",
                "128.0.0.0/1",
            ])
        );
    }

    #[test]
    fn an_empty_family_is_whole_only_when_asked() {
        assert_eq!(
            subtract(&[], &s(&["0.0.0.0/1"]), true),
            s(&["128.0.0.0/1", "::/0"])
        );
        assert!(subtract(&[], &s(&["0.0.0.0/1"]), false).is_empty());
    }

    #[test]
    fn blocks_are_masked_merged_and_bad_entries_ignored() {
        assert_eq!(
            subtract(
                &s(&["10.1.2.3/9", "10.128.0.0/9", "bad", "1.2.3.4/33"]),
                &[],
                false
            ),
            s(&["10.0.0.0/8"])
        );
    }

    #[test]
    fn a_route_wholly_excluded_leaves_nothing() {
        assert!(subtract(&s(&["10.0.0.0/8"]), &s(&["0.0.0.0/0"]), false).is_empty());
        assert!(subtract(&[], &s(&["0.0.0.0/0", "::/0"]), true).is_empty());
    }

    #[test]
    fn ipv6_blocks_split_at_their_edges() {
        assert_eq!(
            subtract(&s(&["2001:db8::/32"]), &s(&["2001:db8::/33"]), false),
            s(&["2001:db8:8000::/33"])
        );
        assert_eq!(
            subtract(&s(&["::/0"]), &s(&["8000::/1"]), false),
            s(&["::/1"])
        );
    }

    #[test]
    fn the_whole_space_stays_one_block() {
        assert_eq!(subtract(&[], &[], true), s(&["0.0.0.0/0", "::/0"]));
    }
}
