//! What a provider is asked and what it answers, by its own shape: the
//! OpenAI-compatible embeddings API (the platform's service, `llama-server` and TEI,
//! `OpenAI` with `dimensions`, an endpoint of an organization's own, and Voyage with
//! `output_dimension` and `input_type`), and Gemini's `batchEmbedContents` with
//! `outputDimensionality` and `taskType`. An answer is decoded as its type, and is one
//! vector of the asked dimensions for each input, in the inputs' order, or none at all.

use fvoci_model::search::embedding::{DIMENSIONS, Embedding, Provider, VectorRefusal};
use serde::{Deserialize, Serialize};

/// What the text sent is for: some providers embed a query and a document apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// What was typed.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the searches ask the query lane from the next layer of the stack, hybrid-search-t2"
        )
    )]
    Query,
    /// A chunk of an organization's text.
    Document,
}

/// Why an answer is no vectors of the inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Undecoded {
    /// It is not the provider's shape.
    Shape,
    /// It has another number of vectors than inputs, or an index twice or out of range.
    Count,
    /// A vector of it is refused.
    Vector(VectorRefusal),
}

#[derive(Serialize)]
struct OpenAiAsked<'a> {
    model: &'a str,
    input: &'a [&'a str],
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding_format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_dimension: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_type: Option<&'static str>,
}

#[derive(Deserialize)]
struct OpenAiAnswer {
    data: Vec<OpenAiVector>,
}

#[derive(Deserialize)]
struct OpenAiVector {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiAsked<'a> {
    requests: Vec<GeminiOne<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiOne<'a> {
    model: String,
    content: GeminiContent<'a>,
    task_type: &'static str,
    output_dimensionality: usize,
}

#[derive(Serialize)]
struct GeminiContent<'a> {
    parts: [GeminiPart<'a>; 1],
}

#[derive(Serialize)]
struct GeminiPart<'a> {
    text: &'a str,
}

#[derive(Deserialize)]
struct GeminiAnswer {
    embeddings: Vec<GeminiVector>,
}

#[derive(Deserialize)]
struct GeminiVector {
    values: Vec<f32>,
}

/// The body asking `provider` for `model`'s vectors of `inputs`.
pub(crate) fn asked(
    provider: Provider,
    model: &str,
    inputs: &[&str],
    purpose: Purpose,
) -> Result<Vec<u8>, serde_json::Error> {
    match provider {
        Provider::Gemini => serde_json::to_vec(&GeminiAsked {
            requests: inputs
                .iter()
                .map(|text| GeminiOne {
                    model: format!("models/{model}"),
                    content: GeminiContent {
                        parts: [GeminiPart { text }],
                    },
                    task_type: match purpose {
                        Purpose::Query => "RETRIEVAL_QUERY",
                        Purpose::Document => "RETRIEVAL_DOCUMENT",
                    },
                    output_dimensionality: DIMENSIONS,
                })
                .collect(),
        }),
        Provider::Hosted | Provider::OpenAi | Provider::Voyage | Provider::Custom => {
            serde_json::to_vec(&OpenAiAsked {
                model,
                input: inputs,
                encoding_format: (provider != Provider::Voyage).then_some("float"),
                dimensions: (provider == Provider::OpenAi).then_some(DIMENSIONS),
                output_dimension: (provider == Provider::Voyage).then_some(DIMENSIONS),
                input_type: (provider == Provider::Voyage).then_some(match purpose {
                    Purpose::Query => "query",
                    Purpose::Document => "document",
                }),
            })
        }
    }
}

/// The vectors `provider` answered with `body` for `count` inputs, in their order.
pub(crate) fn answered(
    provider: Provider,
    body: &[u8],
    count: usize,
) -> Result<Vec<Embedding>, Undecoded> {
    let raw: Vec<Vec<f32>> = match provider {
        Provider::Gemini => {
            let answer: GeminiAnswer =
                serde_json::from_slice(body).map_err(|_| Undecoded::Shape)?;
            answer
                .embeddings
                .into_iter()
                .map(|vector| vector.values)
                .collect()
        }
        Provider::Hosted | Provider::OpenAi | Provider::Voyage | Provider::Custom => {
            let answer: OpenAiAnswer =
                serde_json::from_slice(body).map_err(|_| Undecoded::Shape)?;
            in_order(answer.data, count)?
        }
    };
    if raw.len() != count {
        return Err(Undecoded::Count);
    }
    raw.iter()
        .map(|components| Embedding::parse(components).map_err(Undecoded::Vector))
        .collect()
}

/// The vectors of `data` in the order of their indexes, each of `0..count` once.
fn in_order(data: Vec<OpenAiVector>, count: usize) -> Result<Vec<Vec<f32>>, Undecoded> {
    if data.len() != count {
        return Err(Undecoded::Count);
    }
    let mut ordered: Vec<Option<Vec<f32>>> = vec![None; count];
    for vector in data {
        let slot = ordered.get_mut(vector.index).ok_or(Undecoded::Count)?;
        if slot.replace(vector.embedding).is_some() {
            return Err(Undecoded::Count);
        }
    }
    ordered
        .into_iter()
        .map(|slot| slot.ok_or(Undecoded::Count))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn vector(first: f32) -> Vec<f32> {
        let mut components = vec![0.0; DIMENSIONS];
        components[0] = first;
        components[1] = 1.0;
        components
    }

    #[test]
    fn each_provider_is_asked_for_1024_dimensions_in_its_own_words() {
        let body = |provider, purpose| -> Value {
            serde_json::from_slice(&asked(provider, "m", &["가", "b"], purpose).expect("a body"))
                .expect("JSON")
        };
        let openai = body(Provider::OpenAi, Purpose::Document);
        assert_eq!(openai["dimensions"], 1024);
        assert_eq!(openai["input"], json!(["가", "b"]));
        assert!(openai.get("input_type").is_none());
        let voyage = body(Provider::Voyage, Purpose::Query);
        assert_eq!(
            (
                voyage["output_dimension"].clone(),
                voyage["input_type"].clone()
            ),
            (json!(1024), json!("query"))
        );
        assert!(
            voyage.get("encoding_format").is_none(),
            "Voyage API accepts only null or base64, never float: {voyage}"
        );
        assert_eq!(openai["encoding_format"], json!("float"));
        let hosted = body(Provider::Hosted, Purpose::Query);
        assert!(
            hosted.get("dimensions").is_none(),
            "the platform's model has its own"
        );
        let gemini = body(Provider::Gemini, Purpose::Document);
        assert_eq!(gemini["requests"][1]["outputDimensionality"], 1024);
        assert_eq!(gemini["requests"][1]["taskType"], "RETRIEVAL_DOCUMENT");
        assert_eq!(gemini["requests"][0]["content"]["parts"][0]["text"], "가");
        assert_eq!(gemini["requests"][0]["model"], "models/m");
    }

    #[test]
    fn an_answer_is_one_vector_of_each_input_in_order_or_none() {
        let data = |indexes: &[usize]| -> Vec<u8> {
            let data: Vec<Value> = indexes
                .iter()
                .map(|index| json!({"index": index, "embedding": vector(f32::from(u8::try_from(*index).expect("small")))}))
                .collect();
            serde_json::to_vec(&json!({"data": data, "model": "m"})).expect("JSON")
        };
        let ordered = answered(Provider::Hosted, &data(&[1, 0]), 2).expect("vectors");
        assert!(ordered[0].components()[0].abs() < 1e-6, "index 0 first");
        assert!(ordered[1].components()[0] > 0.5, "index 1 second");
        for (indexes, count) in [
            (&[0][..], 2),
            (&[0, 0][..], 2),
            (&[0, 2][..], 2),
            (&[0, 1, 2][..], 2),
        ] {
            assert_eq!(
                answered(Provider::OpenAi, &data(indexes), count),
                Err(Undecoded::Count),
                "{indexes:?}"
            );
        }
        assert_eq!(
            answered(Provider::Custom, b"{\"data\": 1}", 1),
            Err(Undecoded::Shape)
        );
        assert_eq!(
            answered(Provider::Custom, b"<html>", 1),
            Err(Undecoded::Shape)
        );
        let short =
            serde_json::to_vec(&json!({"data": [{"index": 0, "embedding": vec![0.5_f32; 768]}]}))
                .expect("JSON");
        assert_eq!(
            answered(Provider::Voyage, &short, 1),
            Err(Undecoded::Vector(VectorRefusal::Dimensions(768)))
        );
        let gemini =
            serde_json::to_vec(&json!({"embeddings": [{"values": vector(0.5)}]})).expect("JSON");
        assert_eq!(
            answered(Provider::Gemini, &gemini, 1).map(|v| v.len()),
            Ok(1)
        );
        assert_eq!(
            answered(Provider::Gemini, &gemini, 2).map(|v| v.len()),
            Err(Undecoded::Count)
        );
    }
}
