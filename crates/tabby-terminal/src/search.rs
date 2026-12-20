use regex::Regex;

/// Search match in terminal content
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub text: String,
}

/// Search options
#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub regex: bool,
    pub whole_word: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            regex: false,
            whole_word: false,
        }
    }
}

/// Terminal search engine
pub struct SearchEngine {
    query: String,
    options: SearchOptions,
    matches: Vec<SearchMatch>,
    current_match: usize,
    regex: Option<Regex>,
}

impl SearchEngine {
    /// Create a new search engine
    pub fn new() -> Self {
        Self {
            query: String::new(),
            options: SearchOptions::default(),
            matches: Vec::new(),
            current_match: 0,
            regex: None,
        }
    }

    /// Set search query
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.matches.clear();
        self.current_match = 0;
        self.regex = None;
    }

    /// Set search options
    pub fn set_options(&mut self, options: SearchOptions) {
        self.options = options;
        self.regex = None;
    }

    /// Build regex pattern from query and options
    fn build_regex(&mut self) -> Option<Regex> {
        if self.query.is_empty() {
            return None;
        }

        let mut pattern = self.query.clone();

        if self.options.regex {
            // Use query as-is for regex mode
        } else {
            // Escape special regex characters
            pattern = regex::escape(&pattern);
        }

        if self.options.whole_word {
            pattern = format!(r"\b{}\b", pattern);
        }

        if !self.options.case_sensitive {
            pattern = format!(r"(?i){}", pattern);
        }

        Regex::new(&pattern).ok()
    }

    /// Search in text lines
    pub fn search(&mut self, lines: &[String]) -> &[SearchMatch] {
        if self.query.is_empty() {
            self.matches.clear();
            return &self.matches;
        }

        // Build regex if needed
        if self.regex.is_none() {
            self.regex = self.build_regex();
        }

        let regex = match &self.regex {
            Some(r) => r,
            None => return &self.matches,
        };

        self.matches.clear();

        for (line_idx, line) in lines.iter().enumerate() {
            for mat in regex.find_iter(line) {
                let start_col = line[..mat.start()].chars().count();
                let end_col = line[..mat.end()].chars().count();
                self.matches.push(SearchMatch {
                    line: line_idx,
                    start_col,
                    end_col,
                    text: mat.as_str().to_string(),
                });
            }
        }

        &self.matches
    }

    /// Get current match
    pub fn current_match(&self) -> Option<&SearchMatch> {
        self.matches.get(self.current_match)
    }

    /// Move to next match
    pub fn next_match(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }

        self.current_match = (self.current_match + 1) % self.matches.len();
        self.matches.get(self.current_match)
    }

    /// Move to previous match
    pub fn prev_match(&mut self) -> Option<&SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }

        if self.current_match == 0 {
            self.current_match = self.matches.len() - 1;
        } else {
            self.current_match -= 1;
        }

        self.matches.get(self.current_match)
    }

    /// Get all matches
    pub fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    /// Index of the currently selected match, if any.
    pub fn current_index(&self) -> Option<usize> {
        if self.matches.is_empty() {
            None
        } else {
            Some(self.current_match)
        }
    }

    /// Get match count
    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    /// Clear search
    pub fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
        self.current_match = 0;
        self.regex = None;
    }
}

impl Default for SearchEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_search_creation() {
        let engine = SearchEngine::new();
        assert_eq!(engine.match_count(), 0);
    }

    #[test]
    fn test_simple_search() {
        let mut engine = SearchEngine::new();
        let lines = vec![
            "Hello World".to_string(),
            "Hello Rust".to_string(),
            "Goodbye World".to_string(),
        ];

        engine.set_query("Hello");
        let matches = engine.search(&lines);

        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].line, 0);
        assert_eq!(matches[1].line, 1);
    }

    #[test]
    fn test_case_insensitive_search() {
        let mut engine = SearchEngine::new();
        let lines = vec!["Hello World".to_string(), "hello rust".to_string()];

        engine.set_query("hello");
        let matches = engine.search(&lines);

        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn test_case_sensitive_search() {
        let mut engine = SearchEngine::new();
        let lines = vec!["Hello World".to_string(), "hello rust".to_string()];

        let mut options = SearchOptions::default();
        options.case_sensitive = true;
        engine.set_options(options);

        engine.set_query("Hello");
        let matches = engine.search(&lines);

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 0);
    }

    #[test]
    fn test_regex_search() {
        let mut engine = SearchEngine::new();
        let lines = vec![
            "foo123bar".to_string(),
            "foo456baz".to_string(),
            "no match".to_string(),
        ];

        let mut options = SearchOptions::default();
        options.regex = true;
        engine.set_options(options);

        engine.set_query(r"foo\d+");
        let matches = engine.search(&lines);

        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn test_whole_word_search() {
        let mut engine = SearchEngine::new();
        let lines = vec![
            "hello world".to_string(),
            "helloworld".to_string(),
            "say hello".to_string(),
        ];

        let mut options = SearchOptions::default();
        options.whole_word = true;
        engine.set_options(options);

        engine.set_query("hello");
        let matches = engine.search(&lines);

        assert_eq!(matches.len(), 2);
    }

    #[test]
    fn test_navigation() {
        let mut engine = SearchEngine::new();
        let lines = vec![
            "test".to_string(),
            "test test".to_string(),
        ];

        engine.set_query("test");
        engine.search(&lines);

        assert_eq!(engine.match_count(), 3);

        let first = engine.current_match().unwrap();
        assert_eq!(first.line, 0);

        let second = engine.next_match().unwrap();
        assert_eq!(second.line, 1);

        let third = engine.next_match().unwrap();
        assert_eq!(third.line, 1);

        let back = engine.prev_match().unwrap();
        assert_eq!(back.line, 1);
    }

    #[test]
    fn test_unicode_columns_are_char_based() {
        let mut engine = SearchEngine::new();
        let lines = vec!["你好world".to_string()];
        engine.set_query("world");
        let matches = engine.search(&lines);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].start_col, 2);
        assert_eq!(matches[0].end_col, 7);
    }

    #[test]
    fn test_clear() {
        let mut engine = SearchEngine::new();
        let lines = vec!["test".to_string()];

        engine.set_query("test");
        engine.search(&lines);
        assert_eq!(engine.match_count(), 1);

        engine.clear();
        assert_eq!(engine.match_count(), 0);
    }
}