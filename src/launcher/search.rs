// Returns None when `query` is not a subsequence of `name`.
pub fn score(query: &str, name: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let original: Vec<char> = name.chars().collect();
    let n: Vec<char> = original.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    (0..n.len()).filter(|&i| n[i] == q[0]).filter_map(|start| align(&q, &n, &original, start)).max()
}

fn align(q: &[char], n: &[char], original: &[char], start: usize) -> Option<i32> {
    let (mut total, mut qi) = (0, 0);
    let mut prev: Option<usize> = None;
    for i in start..n.len() {
        if qi == q.len() {
            break;
        }
        if n[i] != q[qi] {
            continue;
        }
        total += 10;
        let word_start = i == 0
            || !n[i - 1].is_alphanumeric()
            || (original[i].is_uppercase() && original[i - 1].is_lowercase());
        if i == 0 {
            total += 25;
        } else if word_start {
            total += 18;
        }
        match prev {
            Some(p) if p + 1 == i => total += 15,
            Some(p) => total -= ((i - p - 1) as i32).min(8),
            None => {}
        }
        prev = Some(i);
        qi += 1;
    }
    (qi == q.len()).then(|| total - (n.len() as i32 / 4))
}

// indices of matching items, best first. `items` is (name, launch count)
pub fn rank(query: &str, items: &[(&str, u32)]) -> Vec<usize> {
    let empty = query.trim().is_empty();
    let mut hits: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, (name, uses))| {
            score(query, name).map(|s| {
                let bonus =
                    if empty { (*uses).min(1_000_000) as i32 } else { (*uses).min(10) as i32 * 2 };
                (s + bonus, i)
            })
        })
        .collect();
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| items[a.1].0.to_lowercase().cmp(&items[b.1].0.to_lowercase()))
    });
    hits.into_iter().map(|h| h.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_subsequence() {
        assert!(score("dsc", "Discord").is_some());
        assert!(score("xyz", "Discord").is_none());
        assert!(score("drocsid", "Discord").is_none());
    }

    #[test]
    fn prefix_beats_scattered() {
        assert!(score("cal", "Calculator").unwrap() > score("cal", "Classic Panel").unwrap());
    }

    #[test]
    fn initials_work() {
        let items = [("Evsc", 0), ("Visual Studio Code", 0)];
        assert_eq!(rank("vsc", &items)[0], 1);
    }

    #[test]
    fn empty_query_orders_by_use_then_name() {
        let items = [("Zed", 0), ("Alpha", 0), ("Mid", 4)];
        assert_eq!(rank("", &items), vec![2, 1, 0]);
    }

    #[test]
    fn non_ascii_does_not_panic() {
        assert!(score("é", "Éclair İstanbul").is_some());
    }
}
