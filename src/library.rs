//! One list of shows out of many sources' results: the same show found on
//! three sources is one title with three ways to watch it.

use crate::providers::Anime;

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub name: String,
    pub sources: Vec<Anime>,
    /// Other names the show goes by, for finding it on more sources.
    pub aliases: Vec<String>,
}

impl Title {
    pub fn single(anime: Anime) -> Self {
        Self {
            name: anime.title.clone(),
            sources: vec![anime],
            aliases: Vec::new(),
        }
    }

    /// A show known only by name, before any source has been found.
    pub fn named(name: &str, aliases: Vec<String>) -> Self {
        Self {
            name: name.to_string(),
            sources: Vec::new(),
            aliases,
        }
    }

    pub fn cover_url(&self) -> &str {
        self.sources
            .iter()
            .map(|a| a.cover_url.as_str())
            .find(|url| !url.is_empty())
            .unwrap_or_default()
    }

    pub fn synopsis(&self) -> Option<&str> {
        self.sources
            .iter()
            .find_map(|a| a.synopsis.as_deref())
            .filter(|s| !s.trim().is_empty())
    }

    pub fn episodes(&self) -> Option<u32> {
        self.sources.iter().filter_map(|a| a.total_episodes).max()
    }

    pub fn anilist_id(&self) -> Option<i64> {
        self.sources.iter().find_map(|a| a.anilist_id)
    }

    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        let names =
            std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str));
        names
            .map(normalize)
            .chain(self.sources.iter().flat_map(keys))
            .filter(|key| !key.is_empty())
    }

    /// Whether `anime` is this show on another source.
    pub fn matches(&self, anime: &Anime) -> bool {
        keys(anime).any(|key| self.keys().any(|known| known == key))
    }
}

fn keys(anime: &Anime) -> impl Iterator<Item = String> + '_ {
    std::iter::once(anime.title.as_str())
        .chain(anime.alt_title.as_deref())
        .map(normalize)
        .filter(|key| !key.is_empty())
}

/// Lower case, letters and digits only, Vietnamese accents folded.
pub fn normalize(text: &str) -> String {
    const ACCENTS: [(&str, char); 7] = [
        ("àáảãạăằắẳẵặâầấẩẫậ", 'a'),
        ("èéẻẽẹêềếểễệ", 'e'),
        ("ìíỉĩị", 'i'),
        ("òóỏõọôồốổỗộơờớởỡợ", 'o'),
        ("ùúủũụưừứửữự", 'u'),
        ("ỳýỷỹỵ", 'y'),
        ("đ", 'd'),
    ];
    let folded: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            ACCENTS
                .iter()
                .find(|(set, _)| set.contains(c))
                .map_or(c, |(_, plain)| *plain)
        })
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Adds one source's results. `order` lists sources by preference.
pub fn merge(titles: &mut Vec<Title>, results: Vec<Anime>, order: &[String]) {
    let rank = |anime: &Anime| order.iter().position(|name| *name == anime.provider);
    for anime in results {
        // Two entries from one source are different shows (a film, a dub).
        let found = titles.iter().position(|title| {
            !title
                .sources
                .iter()
                .any(|known| known.provider == anime.provider)
                && title.matches(&anime)
        });
        match found {
            Some(index) => {
                let title = &mut titles[index];
                title.sources.push(anime);
                title.sources.sort_by_key(rank);
                title.name = title.sources[0].title.clone();
            }
            None => titles.push(Title::single(anime)),
        }
    }
}

/// How well a show's best name matches the query; 0 is no word in common.
fn closeness(title: &Title, query: &str) -> usize {
    let words: Vec<&str> = query.split(' ').collect();
    title
        .keys()
        .map(|key| match () {
            _ if key == query => 1000,
            _ if key.starts_with(query) => 700,
            _ if key.contains(query) => 500,
            _ => {
                words.iter().filter(|word| key.contains(**word)).count() * 300 / words.len().max(1)
            }
        })
        .max()
        .unwrap_or(0)
}

/// Best matches first, and shows on more sources ahead of equal ones.
pub fn rank(titles: &mut [Title], query: &str) {
    let query = normalize(query);
    titles.sort_by_key(|title| {
        std::cmp::Reverse(closeness(title, &query) + title.sources.len() * 50)
    });
}

/// Some sources pad results with loosely related shows. Once the whole
/// query appears in a name, shows sharing no word with it are hidden.
pub fn relevant<'a>(titles: &'a [Title], query: &str) -> Vec<&'a Title> {
    let query = normalize(query);
    let found = titles.iter().any(|title| closeness(title, &query) >= 500);
    titles
        .iter()
        .filter(|title| !found || closeness(title, &query) > 0)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn anime(provider: &str, title: &str, alt: Option<&str>) -> Anime {
        let mut anime = Anime::new(provider, normalize(title).replace(' ', "-"), title);
        anime.alt_title = alt.map(Into::into);
        anime.total_episodes = Some(12);
        anime
    }

    #[test]
    fn the_same_show_on_two_sources_is_one_title() {
        let order = vec!["Miruro".to_string(), "KKPhim".to_string()];
        let mut titles = Vec::new();
        merge(
            &mut titles,
            vec![anime("KKPhim", "Đảo Hải Tặc", Some("One Piece"))],
            &order,
        );
        merge(
            &mut titles,
            vec![
                anime("Miruro", "ONE PIECE", None),
                anime("Miruro", "One Piece Film: Red", None),
            ],
            &order,
        );
        assert_eq!(titles.len(), 2);
        assert_eq!(titles[0].name, "ONE PIECE");
        assert_eq!(titles[0].sources.len(), 2);
    }

    #[test]
    fn exact_matches_rank_first_and_padding_hides() {
        let mut titles = vec![
            Title::single(anime("A", "One Piece Film: Red", None)),
            Title::single(anime("A", "Piece of Cake", None)),
            Title::single(anime("A", "One Piece", None)),
        ];
        rank(&mut titles, "one piece");
        assert_eq!(titles[0].name, "One Piece");
        assert_eq!(titles[2].name, "Piece of Cake");

        let mut titles = vec![Title::single(anime("A", "Girl Friend Beta", None))];
        assert_eq!(relevant(&titles, "frieren").len(), 1);
        titles.push(Title::single(anime("A", "Frieren", None)));
        assert_eq!(relevant(&titles, "frieren").len(), 1);
    }

    #[test]
    fn normalize_folds_accents_and_punctuation() {
        assert_eq!(normalize("Đảo Hải Tặc: Phần 2!"), "dao hai tac phan 2");
    }
}
