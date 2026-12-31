// What the ICU4X crates compile in instead of their own data, if `ICU4X_DATA_DIR` names this folder:
// everything they bring, except the dictionaries that tell where a word ends in Burmese, Khmer, Lao
// and Thai, and where a double click ends in Chinese and Japanese. Those are 3 MB of a window that
// speaks English, and Slint 1.19 cannot be asked to go without them. Names in these scripts are
// still drawn; a long one just finds fewer places to break into lines.
//
// Each of these crates includes this file, so it goes on to the one named after the crate.
include!(concat!(env!("ICU4X_DATA_DIR"), "/", env!("CARGO_PKG_NAME"), ".rs"));
