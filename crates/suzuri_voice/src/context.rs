pub mod lines;
pub mod picture;
pub mod scan;

use std::ops::RangeInclusive;

pub type Rows = RangeInclusive<u32>;
