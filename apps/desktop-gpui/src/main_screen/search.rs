//! Keep the global search on user-facing identifiers. URL paths, parameters and
//! imported tags are still available through the separate list filter.
use super::fold;

pub(super) struct Search {
    title: String,
    username: String,
    domain: String,
}

impl Search {
    pub(super) fn new(title: &str, username: &str, url: &str) -> Self {
        let domain = crate::site_icons::normalize_host(url).unwrap_or_default();
        let title = fold(title);
        let title = title.strip_prefix("https://").or_else(|| title.strip_prefix("http://")).unwrap_or(&title);
        let title = title.strip_prefix("www.").unwrap_or(title);
        let title = if !title.contains(char::is_whitespace) && title.split('/').next().is_some_and(|s| s.contains('.')) {
            title.split(['/', '?', '#']).next().unwrap_or(title)
        } else { title };
        Self { title: title.into(), username: fold(username), domain }
    }

    fn term(&self, query: &str) -> Option<u8> {
        if self.title == query || self.domain == query { return Some(0) }
        if self.title.starts_with(query) || self.domain.starts_with(query) { return Some(1) }
        if self.title.split(|c: char| !c.is_alphanumeric()).any(|s| s.starts_with(query))
            || self.domain.split('.').any(|s| s.starts_with(query)) { return Some(2) }
        if self.title.contains(query) || self.domain.contains(query) { return Some(3) }
        if self.username.starts_with(query) { return Some(4) }
        self.username.contains(query).then_some(5)
    }

    pub(super) fn rank(&self, query: &str) -> Option<u8> {
        self.term(query).or_else(|| {
            let mut terms = query.split_whitespace();
            let first = self.term(terms.next()?)?;
            terms.try_fold(first, |rank, term| Some(rank.max(self.term(term)?)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_prefers_the_service_and_ignores_path_and_query_noise() {
        let q = fold("  INSTA ");
        let score = |title: &str, user: &str, url: &str| Search::new(title, user, url).rank(&q);
        assert_eq!(score("Global", "", "https://exemple.fr/installation"), None);
        assert_eq!(score("http://exemple.fr", "", "https://exemple.fr/?redirect=instagram.com"), None);
        assert_eq!(score("https://exemple.fr/installation", "", ""), None);
        assert_eq!(score("www.instagram.com", "", ""), Some(1));
        assert_eq!(score("Autre", "", "https://www.instagram.com/login"), Some(1));
        assert_eq!(score("Compte Instagram", "", ""), Some(2));
        assert_eq!(score("Compte", "insta@exemple.fr", ""), Some(4));
        let index = Search::new("Instagram", "camille", "");
        assert!(index.rank("insta cam").is_some());
        assert!(index.rank("insta inconnu").is_none());
    }
}
