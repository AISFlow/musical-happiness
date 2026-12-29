//! The closed lists of codes of a person's name: which name they are shown by, their
//! title and their credentials. A code is stored and sent as it is written here.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The text is no code of the list it was read as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a code of this list")]
pub struct UnknownCode;

/// Defines a closed list of codes, stored and sent as the code and shown in the words
/// of the screen's language.
macro_rules! code_list {
    (
        $(#[doc = $doc:literal])*
        $name:ident { $($(#[$variant_meta:meta])* $variant:ident => $code:literal),+ $(,)? }
    ) => {
        $(#[doc = $doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $(
                $(#[$variant_meta])*
                $variant,
            )+
        }

        impl $name {
            /// Every value, in the order of the list.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Every code, in the order of the list.
            pub const CODES: &'static [&'static str] = &[$($code),+];

            /// The value's code.
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $code,)+
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = UnknownCode;

            fn from_str(code: &str) -> Result<Self, UnknownCode> {
                match code {
                    $($code => Ok(Self::$variant),)+
                    _ => Err(UnknownCode),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let code = String::deserialize(deserializer)?;
                code.parse().map_err(|_| {
                    serde::de::Error::unknown_variant(&code, Self::CODES)
                })
            }
        }

        impl utoipa::PartialSchema for $name {
            fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
                let description = [$($doc),*].map(str::trim).join("\n");
                utoipa::openapi::ObjectBuilder::new()
                    .schema_type(utoipa::openapi::schema::Type::String)
                    .enum_values(Some(Self::CODES.iter().copied()))
                    .description(Some(description))
                    .into()
            }
        }

        impl utoipa::ToSchema for $name {
            fn name() -> std::borrow::Cow<'static, str> {
                std::borrow::Cow::Borrowed(stringify!($name))
            }
        }
    };
}

code_list! {
    /// Which name a person is shown by. When it is empty the next one down the list is
    /// taken; the handle is the last.
    NameShown {
        /// The name as they write it, `lastName` and `firstName`.
        Name => "name",
        /// The name in Latin letters, `latinFirstName` and `latinLastName`.
        LatinName => "latin_name",
        /// The name they wrote to be shown by, `customName`.
        CustomName => "custom_name",
        /// The handle.
        Username => "username",
    }
}

impl Default for NameShown {
    /// The first of the list: a new account is shown by its name once it has one.
    fn default() -> Self {
        Self::Name
    }
}

code_list! {
    /// A title written before a person's name.
    Title {
        /// Doctor.
        Dr => "dr",
        /// Professor.
        Prof => "prof",
    }
}

code_list! {
    /// A degree or a professional qualification written after a person's name.
    Credential {
        /// Doctor of Philosophy.
        Phd => "phd",
        /// Doctor of Medicine.
        Md => "md",
        /// Doctor of Dental Surgery.
        Dds => "dds",
        /// Juris Doctor.
        Jd => "jd",
        /// Doctor of Education.
        Edd => "edd",
        /// Master of Business Administration.
        Mba => "mba",
        /// Master of Science.
        Ms => "ms",
        /// Master of Arts.
        Ma => "ma",
        /// Certified Public Accountant.
        Cpa => "cpa",
        /// Chartered Financial Analyst.
        Cfa => "cfa",
        /// Professional Engineer.
        Pe => "pe",
        /// Registered Nurse.
        Rn => "rn",
        /// Attorney at law in Korea (변호사).
        KrAttorney => "kr_attorney",
        /// Patent attorney in Korea (변리사).
        KrPatentAttorney => "kr_patent_attorney",
        /// Certified tax accountant in Korea (세무사).
        KrTaxAccountant => "kr_tax_accountant",
        /// Certified public accountant in Korea (공인회계사).
        KrCpa => "kr_cpa",
        /// Registered architect in Korea (건축사).
        KrArchitect => "kr_architect",
        /// Professional engineer in Korea (기술사).
        KrProfessionalEngineer => "kr_professional_engineer",
        /// Pharmacist in Korea (약사).
        KrPharmacist => "kr_pharmacist",
        /// Doctor of Korean medicine (한의사).
        KrKoreanMedicineDoctor => "kr_korean_medicine_doctor",
    }
}
