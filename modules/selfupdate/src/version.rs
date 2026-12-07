//! `MAJOR.MINOR.PATCH[-pre]` versions (tags are `v` + version). A release sorts after its own pre-releases
//! (`1.0.0-test` < `1.0.0`); pre-release labels compare as text.

use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub nums: [u32; 3],
    pub pre: Option<String>,
}

impl Version {
    /// Strict: three numbers without leading zeros, optional `-label` of `[0-9A-Za-z.-]`, at most 32 characters.
    pub fn parse(s: &str) -> Option<Version> {
        if s.is_empty() || s.len() > 32 {
            return None;
        }
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (s, None),
        };
        if let Some(p) = pre
            && (p.is_empty() || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
        {
            return None;
        }
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        let mut nums = [0u32; 3];
        for (i, p) in parts.iter().enumerate() {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                return None;
            }
            nums[i] = p.parse().ok()?;
        }
        Some(Version {
            nums,
            pre: pre.map(str::to_string),
        })
    }

    pub fn is_pre(&self) -> bool {
        self.pre.is_some()
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        self.nums.cmp(&o.nums).then_with(|| match (&self.pre, &o.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => a.cmp(b),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c] = self.nums;
        match &self.pre {
            Some(p) => write!(f, "{a}.{b}.{c}-{p}"),
            None => write!(f, "{a}.{b}.{c}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn parses_strictly() {
        assert_eq!(v("1.0.0").nums, [1, 0, 0]);
        assert_eq!(v("0.0.2-test").pre.as_deref(), Some("test"));
        for bad in [
            "",
            "1.0",
            "1.0.0.0",
            "01.0.0",
            "1.0.0-",
            "1.0.0-a b",
            "v1.0.0",
            "1.x.0",
            "1.0.0+b",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn orders_like_semver() {
        assert!(v("0.0.2-test") > v("0.0.1-test"));
        assert!(v("1.0.0") > v("1.0.0-test"));
        assert!(v("1.0.0") > v("0.0.2-test"));
        assert!(v("0.10.0") > v("0.9.9"));
        assert_eq!(v("1.2.3"), v("1.2.3"));
        assert_eq!(v("1.2.3-x").to_string(), "1.2.3-x");
    }
}
