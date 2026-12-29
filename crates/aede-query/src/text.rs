/// Matching key: lowercase, without diacritics, without punctuation,
/// with normalized spacing and the leading article moved.
///
/// ```
/// use aede_query::normalize;
/// assert_eq!(normalize("The Beatles"), normalize("Beatles, The"));
/// assert_eq!(normalize("Björk"), "bjork");
/// ```
pub fn normalize(input: &str) -> String {
    // Avoid allocating an iterator buffer for every character of every
    // catalogue name. Keep whole-string lowercasing for contextual case rules.
    let lower = input.trim().to_lowercase();
    let mut cleaned = String::with_capacity(lower.len());
    let mut last_was_space = true;
    for ch in lower.chars() {
        if let Some(letters) = replacement(ch) {
            cleaned.push_str(letters);
            last_was_space = false;
        } else if ch.is_alphanumeric() {
            cleaned.push(ch);
            last_was_space = false;
        } else if !last_was_space {
            cleaned.push(' ');
            last_was_space = true;
        }
    }
    if cleaned.ends_with(' ') {
        cleaned.pop();
    }
    strip_leading_article(cleaned)
}

/// A textual search falls back to the original spelling when folding erases it.
pub enum SearchText<'a> {
    /// The normalized spelling contains searchable letters or digits.
    Folded(String),
    /// Only the original spelling can distinguish this search.
    Literal(&'a str),
}

impl<'a> SearchText<'a> {
    /// Prepares a search term, returning `None` for blank input.
    pub fn new(value: &'a str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        let folded = normalize(value);
        Some(if folded.is_empty() {
            Self::Literal(value)
        } else {
            Self::Folded(folded)
        })
    }

    /// The prepared spelling used for comparisons.
    pub fn needle(&self) -> &str {
        match self {
            Self::Folded(text) => text,
            Self::Literal(text) => text,
        }
    }

    /// Return the owned spelling used for lookup.
    pub fn into_key(self) -> String {
        match self {
            Self::Folded(key) => key,
            Self::Literal(name) => name.to_owned(),
        }
    }

    /// Prepare a candidate using the same mode as the search term.
    pub fn name_key<'b>(&self, name: &'b str) -> std::borrow::Cow<'b, str> {
        match self {
            Self::Folded(_) => normalize(name).into(),
            Self::Literal(_) => name.trim().into(),
        }
    }

    /// Compares the entire value using the search term's comparison mode.
    pub fn matches_exactly(&self, value: &str) -> bool {
        self.name_key(value).as_ref() == self.needle()
    }

    /// Tests for a substring using the search term's comparison mode.
    pub fn occurs_in(&self, value: &str) -> bool {
        self.name_key(value).contains(self.needle())
    }
}

fn strip_leading_article(s: String) -> String {
    const ARTICLES: [&str; 6] = ["the", "le", "la", "les", "der", "die"];
    // The "beatles the" form produced by normalizing "Beatles, The".
    if let Some((base, article)) = s.rsplit_once(' ')
        && ARTICLES.contains(&article)
    {
        return base.to_string();
    }
    if let Some((article, rest)) = s.split_once(' ')
        && ARTICLES.contains(&article)
    {
        return rest.to_string();
    }
    s
}

/// ASCII folding of the accented characters most common in Western artist
/// names. Deliberately limited: no transliteration of Cyrillic or Greek,
/// which must stay distinct.
pub fn fold_char(c: char) -> std::vec::IntoIter<char> {
    replacement(c)
        .map_or_else(|| vec![c], |letters| letters.chars().collect())
        .into_iter()
}

fn replacement(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'č' => "c",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => "i",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => "u",
        'ý' | 'ÿ' => "y",
        'ž' | 'ź' | 'ż' => "z",
        'š' | 'ś' => "s",
        'ř' => "r",
        'ł' => "l",
        'đ' | 'ð' => "d",
        'ť' => "t",
        'æ' => "ae",
        'œ' => "oe",
        'ß' => "ss",
        'þ' => "th",
        _ => return None,
    })
}
