/// Matching key: lowercase, without diacritics, without punctuation,
/// with normalized spacing and the leading article moved.
///
/// ```
/// use aede_query::normalize;
/// assert_eq!(normalize("The Beatles"), normalize("Beatles, The"));
/// assert_eq!(normalize("Björk"), "bjork");
/// ```
pub fn normalize(input: &str) -> String {
    let folded: String = input
        .trim()
        .to_lowercase()
        .chars()
        .flat_map(fold_char)
        .collect();

    let mut cleaned = String::with_capacity(folded.len());
    let mut last_was_space = true;
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            cleaned.push(ch);
            last_was_space = false;
        } else if !last_was_space {
            cleaned.push(' ');
            last_was_space = true;
        }
    }
    let cleaned = cleaned.trim().to_string();
    strip_leading_article(&cleaned)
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

fn strip_leading_article(s: &str) -> String {
    const ARTICLES: [&str; 6] = ["the ", "le ", "la ", "les ", "der ", "die "];
    // The "beatles the" form produced by normalizing "Beatles, The".
    for article in ARTICLES {
        let suffix = format!(" {}", article.trim());
        if let Some(base) = s.strip_suffix(&suffix)
            && !base.is_empty()
        {
            return base.to_string();
        }
    }
    for article in ARTICLES {
        if let Some(rest) = s.strip_prefix(article)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    s.to_string()
}

/// ASCII folding of the accented characters most common in Western artist
/// names. Deliberately limited: no transliteration of Cyrillic or Greek,
/// which must stay distinct.
pub fn fold_char(c: char) -> std::vec::IntoIter<char> {
    let replacement: &str = match c {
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
        other => return vec![other].into_iter(),
    };
    replacement.chars().collect::<Vec<_>>().into_iter()
}
