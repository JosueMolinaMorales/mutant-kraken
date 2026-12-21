use std::{fmt, str::FromStr};

use rand::{seq::SliceRandom, Rng};

use crate::error::{MutantKrakenError, Result};

// TODO: Add more exceptions, and move to a separate file
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Copy, Clone)]
pub enum KotlinExceptions {
    ArithmeticException,
    NullPointerException,
    IllegalArgumentException,
    IllegalStateException,
    IndexOutOfBoundsException,
    NoSuchElementException,
    UnsupportedOperationException,
}

impl fmt::Display for KotlinExceptions {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            KotlinExceptions::ArithmeticException => write!(f, "ArithmeticException"),
            KotlinExceptions::NullPointerException => write!(f, "NullPointerException"),
            KotlinExceptions::IllegalArgumentException => write!(f, "IllegalArgumentException"),
            KotlinExceptions::IllegalStateException => write!(f, "IllegalStateException"),
            KotlinExceptions::IndexOutOfBoundsException => write!(f, "IndexOutOfBoundsException"),
            KotlinExceptions::NoSuchElementException => write!(f, "NoSuchElementException"),
            KotlinExceptions::UnsupportedOperationException => {
                write!(f, "UnsupportedOperationException")
            }
        }
    }
}

impl FromStr for KotlinExceptions {
    type Err = MutantKrakenError;

    fn from_str(s: &str) -> Result<Self> {
        let res = match s {
            "ArithmeticException" => KotlinExceptions::ArithmeticException,
            "NullPointerException" => KotlinExceptions::NullPointerException,
            "IllegalArgumentException" => KotlinExceptions::IllegalArgumentException,
            "IllegalStateException" => KotlinExceptions::IllegalStateException,
            "IndexOutOfBoundsException" => KotlinExceptions::IndexOutOfBoundsException,
            "NoSuchElementException" => KotlinExceptions::NoSuchElementException,
            "UnsupportedOperationException" => KotlinExceptions::UnsupportedOperationException,
            _ => return Err(MutantKrakenError::ConversionError),
        };
        Ok(res)
    }
}

impl KotlinExceptions {
    pub fn get_all_exceptions() -> Vec<KotlinExceptions> {
        vec![
            KotlinExceptions::ArithmeticException,
            KotlinExceptions::NullPointerException,
            KotlinExceptions::IllegalArgumentException,
            KotlinExceptions::IllegalStateException,
            KotlinExceptions::IndexOutOfBoundsException,
            KotlinExceptions::NoSuchElementException,
            KotlinExceptions::UnsupportedOperationException,
        ]
    }

    pub fn get_random_exception(&self, rng: &mut impl Rng) -> KotlinExceptions {
        let exceptions = KotlinExceptions::get_all_exceptions();
        let mut rnd = self;
        while rnd == self {
            rnd = exceptions
                .choose(rng)
                .expect("get_all_exceptions returns a fixed non-empty list");
        }

        *rnd
    }
}

mutant_kraken_macros::generate_kotlin_types_enum!();

#[cfg(test)]
mod tests {
    use crate::kotlin_types::{NAMED_TYPES, NON_NAMED_TYPES};

    use super::{KotlinExceptions, KotlinTypes};

    #[test]
    fn should_successfully_convert_kotlin_types() {
        let res = KotlinTypes::new("value_argument").unwrap();
        assert!(res == KotlinTypes::ValueArgument);
    }

    #[test]
    fn should_return_an_err_for_converting_kotlin_types() {
        let res = KotlinTypes::new("Not_valid_Type");
        assert!(res.is_err());
    }

    #[test]
    fn should_successfully_convert_kotlin_types_to_string() {
        let res = KotlinTypes::ValueArgument.as_str();
        assert!(res == "value_argument");
    }

    #[test]
    fn should_successfully_convert_non_named_type() {
        let non_named_type = NON_NAMED_TYPES[0];
        let res = KotlinTypes::new(non_named_type).unwrap();
        assert!(res == KotlinTypes::NonNamedType(non_named_type.to_string()));
    }

    #[test]
    fn should_successfully_convert_non_named_type_to_string() {
        let non_named_type = NON_NAMED_TYPES[0];
        let res = KotlinTypes::NonNamedType(non_named_type.to_string()).as_str();
        assert!(res == *non_named_type);
    }

    #[test]
    fn should_convert_multi_word_type_to_string() {
        assert_eq!(KotlinTypes::SimpleIdentifier.as_str(), "simple_identifier");
        assert_eq!(KotlinTypes::RemoveOperator.as_str(), "remove_operator");
        assert_eq!(KotlinTypes::ERROR.as_str(), "ERROR");
    }

    #[test]
    fn should_round_trip_every_named_type() {
        for name in NAMED_TYPES {
            let t = KotlinTypes::new(name).unwrap();
            assert_eq!(t.as_str(), *name);
        }
    }

    #[test]
    fn should_round_trip_every_non_named_type() {
        for s in NON_NAMED_TYPES {
            let t = KotlinTypes::new(s).unwrap();
            assert_eq!(t.as_str(), *s);
        }
    }

    #[test]
    fn exceptions_print_real_kotlin_exception_names() {
        // Names from kotlin.* / java.lang.*, which are in scope in any Kotlin file.
        let real = [
            "ArithmeticException",
            "NullPointerException",
            "IllegalArgumentException",
            "IllegalStateException",
            "IndexOutOfBoundsException",
            "NoSuchElementException",
            "UnsupportedOperationException",
        ];
        let all = KotlinExceptions::get_all_exceptions();
        assert_eq!(all.len(), real.len());
        for e in all {
            let text = e.to_string();
            assert!(real.contains(&text.as_str()), "{text}");
            assert_eq!(text.parse::<KotlinExceptions>().unwrap(), e);
        }
    }
}
