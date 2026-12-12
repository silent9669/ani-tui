//! Merging search results from several sources into one list of shows.

use crate::providers::Anime;

/// One show, with every source that has it.
#[derive(Debug, Clone)]
pub struct Title {
    pub name: String,
    pub sources: Vec<Anime>,
}

impl Title {
    pub fn single(anime: Anime) -> Self {
        Self {
            name: anime.title.clone(),
            sources: vec![anime],
        }
    }

    fn keys(&self) -> impl Iterator<Item = String> + '_ {
        self.sources.iter().flat_map(keys)
    }

    pub fn cover_url(&self) -> &str {
        self.sources
            .iter()
            .map(|anime| anime.cover_url.as_str())
            .find(|url| !url.is_empty())
            .unwrap_or_default()
    }
}

fn keys(anime: &Anime) -> impl Iterator<Item = String> + '_ {
    std::iter::once(anime.title.as_str())
        .chain(anime.alt_title.as_deref())
        .map(normalize)
        .filter(|key| !key.is_empty())
}

/// Lower case, no punctuation and no Vietnamese accents.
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
                .find(|(accented, _)| accented.contains(c))
                .map_or(c, |(_, plain)| *plain)
        })
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Adds one source's results. `order` lists source names by preference.
pub fn merge(titles: &mut Vec<Title>, results: Vec<Anime>, order: &[String]) {
    let rank = |anime: &Anime| order.iter().position(|name| *name == anime.provider);
    for anime in results {
        let found = titles.iter().position(|title| {
            // Two entries from one source are different shows (a film, a dub).
            !title
                .sources
                .iter()
                .any(|known| known.provider == anime.provider)
                && keys(&anime).any(|key| title.keys().any(|known| known == key))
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

/// How well the best name of a show matches: 0 is no word in common.
fn closeness(title: &Title, query: &str) -> usize {
    let words: Vec<&str> = query.split(' ').collect();
    title
        .keys()
        .map(|key| {
            if key == query {
                1000
            } else if key.starts_with(query) {
                700
            } else if key.contains(query) {
                500
            } else {
                words.iter().filter(|word| key.contains(**word)).count() * 300 / words.len()
            }
        })
        .max()
        .unwrap_or(0)
}

/// Best matches first; equal matches keep the order they arrived in.
pub fn rank(titles: &mut [Title], query: &str) {
    let query = normalize(query);
    titles.sort_by_key(|title| {
        std::cmp::Reverse(closeness(title, &query) + title.sources.len() * 50)
    });
}

/// Some sources pad results with loosely related shows. Once the whole query
/// is found in a name, shows sharing no word with it are hidden.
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
    use crate::providers::Language;

    pub(crate) fn anime(provider: &str, title: &str, alt: Option<&str>) -> Anime {
        Anime {
            id: normalize(title).replace(' ', "-"),
            provider: provider.into(),
            title: title.into(),
            alt_title: alt.map(Into::into),
            cover_url: String::new(),
            language: Language::English,
            total_episodes: Some(12),
            synopsis: None,
            anilist_id: None,
        }
    }

    #[test]
    fn same_show_from_different_sources_is_one_title() {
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
    fn exact_match_ranks_first() {
        let mut titles = vec![
            Title::single(anime("A", "One Piece Film: Red", None)),
            Title::single(anime("A", "Piece of Cake", None)),
            Title::single(anime("A", "One Piece", None)),
        ];
        rank(&mut titles, "one piece");
        assert_eq!(titles[0].name, "One Piece");
        assert_eq!(titles[2].name, "Piece of Cake");
    }

    #[test]
    fn unrelated_padding_is_hidden_once_the_query_is_found() {
        let other = Title::single(anime("A", "Girl Friend Beta", None));
        let mut titles = vec![other.clone()];
        // Nothing matches by name, so the source may know another name.
        assert_eq!(relevant(&titles, "frieren").len(), 1);
        titles.push(Title::single(anime("A", "Frieren", None)));
        assert_eq!(relevant(&titles, "frieren").len(), 1);
        assert_eq!(relevant(&titles, "frieren")[0].name, "Frieren");
    }

    #[test]
    fn normalize_ignores_accents_and_punctuation() {
        assert_eq!(normalize("Đảo Hải Tặc: Phần 2!"), "dao hai tac phan 2");
    }
}
