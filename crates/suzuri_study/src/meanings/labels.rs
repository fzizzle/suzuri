//! The name of a quantity right before its sign: "a tube of inner radius `$R$`", "call the common
//! value `$k$`". Only words that are known here are a name, and nothing else may stand between.

use std::ops::Range;

use super::words::FORMULA;

/// Words for quantities. Those of one row can stand for each other.
const QUANTITIES: &[&[&str]] = &[
    &["length", "span", "longueur", "portée"],
    &["height", "depth", "hauteur", "profondeur"],
    &["width", "breadth", "largeur"],
    &["radius", "rayon"],
    &["diameter", "diamètre"],
    &["thickness", "épaisseur"],
    &["distance", "gap"],
    &["area", "section", "cross-section", "aire", "surface"],
    &["volume"],
    &["speed", "velocity", "vitesse"],
    &["acceleration", "accélération"],
    &["mass", "masse"],
    &["inertia", "inertie"],
    &["density", "densité"],
    &["displacement", "deflection", "sag", "déplacement", "flèche"],
    &["rotation", "angle"],
    &["force", "effort", "load", "pull", "thrust", "charge"],
    &["force", "effort", "weight", "poids"],
    &["force", "effort", "tension"],
    &["force", "effort", "reaction", "réaction"],
    &["force", "effort", "friction", "frottement"],
    &["moment", "torque", "couple"],
    &["pressure", "pression"],
    &["temperature", "température"],
    &["stress", "contrainte"],
    &["strain", "déformation"],
    &["stiffness", "raideur", "rigidity", "rigidité"],
    &["modulus", "module"],
    &["conductivity", "conductivité"],
    &["viscosity", "viscosité"],
    &["energy", "énergie"],
    &["work", "travail"],
    &["power", "puissance"],
    &["time", "temps", "duration", "durée"],
    &["period", "période"],
    &["frequency", "fréquence"],
    &["slope", "pente"],
    &["flux"],
    &["voltage"],
    &["inductance"],
];

/// These come before the word for the quantity.
const BEFORE: &[&str] = &[
    "inner",
    "outer",
    "internal",
    "external",
    "total",
    "mean",
    "average",
    "maximum",
    "minimum",
    "initial",
    "final",
    "critical",
    "applied",
    "imposed",
    "constant",
    "uniform",
    "distributed",
    "vertical",
    "horizontal",
    "axial",
    "radial",
    "tangential",
    "angular",
    "linear",
    "normal",
    "shear",
    "bending",
    "twisting",
    "cross-sectional",
    "lateral",
    "second",
    "young's",
    "young’s",
    "elastic",
    "dynamic",
    "kinematic",
    "static",
    "kinetic",
    "potential",
    "thermal",
    "fluid",
    "heat",
    "natural",
    "relative",
    "overall",
];
/// And these after it, in French.
const AFTER: &[&str] = &[
    "intérieur",
    "intérieure",
    "extérieur",
    "extérieure",
    "interne",
    "externe",
    "total",
    "totale",
    "moyen",
    "moyenne",
    "maximal",
    "maximale",
    "initial",
    "initiale",
    "final",
    "finale",
    "critique",
    "imposé",
    "imposée",
    "constant",
    "constante",
    "uniforme",
    "répartie",
    "linéique",
    "volumique",
    "vertical",
    "verticale",
    "horizontal",
    "horizontale",
    "axial",
    "axiale",
    "radial",
    "radiale",
    "angulaire",
    "normal",
    "normale",
    "tranchant",
    "fléchissant",
    "quadratique",
    "d'young",
    "d’young",
];

/// Whether the word tells one of several quantities of a kind from the others: the inner radius is
/// not just any radius.
pub(super) fn tells_which(word: &str) -> bool {
    const WHICH: &[&str] = &[
        "inner",
        "outer",
        "internal",
        "external",
        "total",
        "mean",
        "average",
        "maximum",
        "minimum",
        "initial",
        "final",
        "critical",
        "relative",
        "intérieur",
        "intérieure",
        "extérieur",
        "extérieure",
        "interne",
        "externe",
        "totale",
        "moyen",
        "moyenne",
        "maximal",
        "maximale",
        "initiale",
        "finale",
        "critique",
    ];
    WHICH.contains(&word)
}

/// Whether one word can stand for the other.
pub(super) fn is_alike(one: &str, other: &str) -> bool {
    one == other
        || QUANTITIES
            .iter()
            .any(|words| words.contains(&one) && words.contains(&other))
}

pub(super) fn is_quantity(word: &str) -> bool {
    QUANTITIES.iter().any(|words| words.contains(&word))
}

/// Whether a quantity comes first without an article: "distance along the bar", but not "time
/// independent".
pub(super) fn begins_with_quantity(words: &str) -> bool {
    const LEADS_ON: &[&str] = &[
        "of", "in", "on", "at", "along", "from", "per", "to", "between", "across", "through", "and",
    ];
    let mut words = words
        .split(' ')
        .skip_while(|word| BEFORE.contains(word))
        .map(|word| (word, word.trim_end_matches([',', ';', '.', ')'])));
    let Some((written, noun)) = words.next() else {
        return false;
    };
    let ends = written != noun
        || words
            .next()
            .is_none_or(|(_, next)| LEADS_ON.contains(&next));
    is_quantity(noun) && ends
}

/// A word, and where it begins in the text.
type Word<'a> = (usize, &'a str);

/// Where the name of the sign that comes right after this text is in it.
pub(super) fn name_before(before: &str) -> Option<Range<usize>> {
    let end = before.strip_suffix(' ')?.len();
    let mut words = Vec::new();
    let mut at = 0;
    for word in before[..end].split(' ') {
        // The article of "l'aire" is a word by itself.
        let article = ["l'", "l’", "d'", "d’", "L'", "L’", "D'", "D’"]
            .iter()
            .find(|article| word.starts_with(**article) && !AFTER.contains(&word));
        let cut = article.map_or(0, |article| article.len());
        if cut > 0 {
            words.push((at, &word[..cut]));
        }
        words.push((at + cut, &word[cut..]));
        at += word.len() + 1;
    }
    let start = called(&words).or_else(|| quantity(&words)).or_else(|| {
        // The object in “length of the rail” belongs to the name.
        let [before @ .., (_, "of"), (_, "the"), (_, object)] = words.as_slice() else {
            return None;
        };
        if object.is_empty() || !object.chars().all(char::is_alphabetic) {
            return None;
        }
        quantity(before)
    })?;
    Some(start..end)
}

/// Where the quantity begins with which the words end.
fn quantity(words: &[Word]) -> Option<usize> {
    let mut first = phrase(words)?;
    while let Some((of, rest)) = words[..first].split_last()
        && is_of(of.1)
        && let Some(longer) = phrase(rest)
    {
        first = longer;
    }
    // Something else may have been left out before it.
    ends_before(&words[..first]).then(|| words[first].0)
}

/// Which word begins the quantity at the end of the words: "inner radius", "rayon intérieur".
fn phrase(words: &[Word]) -> Option<usize> {
    let known = |index: usize, words_known: &[&str]| {
        words_known.contains(&words[index].1.to_lowercase().as_str())
    };
    let mut noun = words.len().checked_sub(1)?;
    while noun > 0 && known(noun, AFTER) && !is_quantity(&words[noun].1.to_lowercase()) {
        noun -= 1;
    }
    if !is_quantity(&words[noun].1.to_lowercase()) {
        return None;
    }
    let mut first = noun;
    while first > 0 && known(first - 1, BEFORE) {
        first -= 1;
    }
    Some(first)
}

fn is_of(word: &str) -> bool {
    matches!(word, "of" | "de" | "du" | "d'" | "d’")
}

/// Whether a name can begin after these words. "The inner and outer radius" are two, and the centre
/// of a mass is no mass.
fn ends_before(words: &[Word]) -> bool {
    const LEADS: &[&str] = &[
        "the", "a", "an", "its", "their", "this", "each", "same", "with", "has", "have", "under",
        "at", "by", "for", "to", "le", "la", "l'", "l’", "un", "une", "son", "sa", "leur", "ce",
        "cette", "avec", "sous", "par", "ont", "à",
    ];
    /// What is told of these is not the quantity itself.
    const OTHERS: &[&str] = &[
        "centre",
        "center",
        "middle",
        "change",
        "changes",
        "rate",
        "unit",
        "axis",
        "point",
        "state",
        "loss",
        "ratio",
        "half",
        "part",
        "derivative",
        "integral",
        "sum",
        "product",
        "gradient",
        "square",
        "coefficient",
        "factor",
        "balance",
        "conservation",
        "perte",
        "unité",
        "milieu",
        "axe",
        "variation",
        "taux",
        "rapport",
        "moitié",
        "somme",
        "coefficients",
    ];
    let Some(((_, last), rest)) = words.split_last() else {
        return true;
    };
    let last = last.to_lowercase();
    let is_after_sign = |words: &[Word]| {
        let word = words.last().map_or("", |(_, word)| *word);
        word.contains(FORMULA) || word.chars().next().is_some_and(|c| c.is_ascii_digit())
    };
    if is_of(&last) {
        let whose = rest.last().map(|(_, word)| word.to_lowercase());
        return whose.is_none_or(|whose| !OTHERS.contains(&whose.as_str()));
    }
    if matches!(last.as_str(), "and" | "et" | "or" | "ou") {
        return is_after_sign(rest) || rest.last().is_some_and(|(_, word)| word.ends_with(','));
    }
    if last.ends_with([',', ';']) {
        let word = last.trim_end_matches([',', ';']);
        return !is_quantity(word) && !BEFORE.contains(&word);
    }
    last.ends_with([':', '.', '(']) || LEADS.contains(&last.as_str())
}

/// "Call the common value `$k$`": here any words are a name.
fn called(words: &[Word]) -> Option<usize> {
    const LONGEST: usize = 4;
    let is = |index: usize, wanted: &[&str]| {
        wanted.contains(&words[index].1.to_lowercase().trim_start_matches('('))
    };
    let call = words
        .iter()
        .rposition(|(_, word)| {
            let word = word.to_lowercase();
            matches!(word.as_str(), "call" | "name" | "appelons" | "notons")
        })
        .filter(|call| call + 2 < words.len())?;
    let first = call + 2;
    let is_plain = |(_, word): &Word| word.chars().all(|c| c.is_alphabetic() || c == '-');
    let has_article = is(call + 1, &["the", "this", "le", "la", "l'", "l’"]);
    (has_article && words.len() - first <= LONGEST && words[first..].iter().all(is_plain))
        .then(|| words[first].0)
}
