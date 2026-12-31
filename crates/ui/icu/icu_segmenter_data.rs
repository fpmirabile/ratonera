// The tables that icu_segmenter 2.4 uses, and "not found" for its dictionaries, which it takes for
// an answer. After an update that needs another table it does not compile, and says which.
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_grapheme_cluster_v1.rs.data"));
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_line_v1.rs.data"));
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_sentence_v1.rs.data"));
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_sentence_override_v1.rs.data"));
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_word_v1.rs.data"));
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/data/segmenter_break_word_override_v1.rs.data"));

#[macro_export]
macro_rules! make_provider {
    ($provider:ty) => {
        impl $provider {
            // The tables ask for it.
            pub(crate) const MUST_USE_MAKE_PROVIDER_MACRO: () = ();
        }
        icu_provider::marker::impl_data_provider_never_marker!($provider);
    };
}

#[macro_export]
macro_rules! no_dictionary {
    ($provider:ty, $marker:ident) => {
        impl icu_provider::DataProvider<icu::segmenter::provider::$marker> for $provider {
            fn load(
                &self,
                request: icu_provider::DataRequest,
            ) -> Result<
                icu_provider::DataResponse<icu::segmenter::provider::$marker>,
                icu_provider::DataError,
            > {
                let which = <icu::segmenter::provider::$marker as icu_provider::DataMarker>::INFO;
                Err(icu_provider::DataErrorKind::IdentifierNotFound.with_req(which, request))
            }
        }
    };
}

#[macro_export]
macro_rules! impl_segmenter_dictionary_auto_v2 {
    ($provider:ty) => {
        no_dictionary!($provider, SegmenterDictionaryAutoV2);
    };
}

#[macro_export]
macro_rules! impl_segmenter_dictionary_extended_v2 {
    ($provider:ty) => {
        no_dictionary!($provider, SegmenterDictionaryExtendedV2);
    };
}
