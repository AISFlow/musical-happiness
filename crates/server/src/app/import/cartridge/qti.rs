//! The quizzes of a Common Cartridge (QTI 1.2 `questestinterop`), read through the
//! bounded [`XmlWalk`] into their questions, choices and right answers, and written as
//! Markdown a unit's body holds: each question numbered, its choices listed, and the
//! answers hidden in a toggle below. The body has no quiz block of its own.

use std::collections::BTreeSet;

use super::super::xml_walk::{XmlRefusal, XmlStep, XmlWalk};

/// The deepest elements of an assessment nest.
const MAX_DEPTH: usize = 48;
/// The most questions of one quiz read; the rest are counted.
const MAX_QUESTIONS: usize = 200;
/// The most choices of one question read.
const MAX_CHOICES: usize = 26;
/// The most characters read of a question's or a choice's text.
const MAX_TEXT_CHARS: usize = 20_000;

/// A text of a quiz, as its `mattext` writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct QuizText {
    pub(super) text: String,
    /// Whether the text is HTML (`texttype="text/html"`), not plain text.
    pub(super) html: bool,
}

/// A question of a quiz.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Question {
    pub(super) prompt: QuizText,
    /// Its choices: their identifiers and texts, in order.
    pub(super) choices: Vec<(String, QuizText)>,
    /// The identifiers of the right choices.
    pub(super) correct: BTreeSet<String>,
}

/// A quiz: its title and questions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Quiz {
    pub(super) title: Option<String>,
    pub(super) questions: Vec<Question>,
    /// Questions past [`MAX_QUESTIONS`], left out.
    pub(super) left_out: usize,
}

/// The answer a response condition gives while it is read.
#[derive(Debug, Default)]
struct Condition {
    idents: Vec<String>,
    scores: bool,
}

/// Reads a QTI 1.2 assessment.
pub(super) fn read_quiz(bytes: &[u8]) -> Result<Quiz, XmlRefusal> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut walk = XmlWalk::new(bytes, MAX_DEPTH);
    let mut path: Vec<String> = Vec::new();
    let mut quiz = Quiz::default();
    let mut question: Option<Question> = None;
    let mut label: Option<String> = None;
    let mut condition: Option<Condition> = None;
    loop {
        let element = match walk.next_step()? {
            XmlStep::Open(element) => element,
            XmlStep::Close => {
                match path.pop().as_deref() {
                    Some("item") => {
                        if let Some(done) = question.take() {
                            if quiz.questions.len() < MAX_QUESTIONS {
                                quiz.questions.push(done);
                            } else {
                                quiz.left_out += 1;
                            }
                        }
                    }
                    Some("response_label") => label = None,
                    Some("respcondition") => {
                        if let (Some(done), Some(asked)) = (condition.take(), question.as_mut())
                            && done.scores
                        {
                            asked.correct.extend(done.idents);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            XmlStep::Text(_) => continue,
            XmlStep::End => return Ok(quiz),
        };
        let within = |name: &str| path.iter().any(|open| open == name);
        match element.name.as_str() {
            "assessment" if quiz.title.is_none() => {
                quiz.title = element.attribute("title").map(str::to_owned);
            }
            "item" => question = Some(Question::default()),
            "response_label" => {
                label = element.attribute("ident").map(str::to_owned);
                if let (Some(asked), Some(ident)) = (question.as_mut(), label.as_ref())
                    && asked.choices.len() < MAX_CHOICES
                {
                    asked.choices.push((ident.clone(), QuizText::default()));
                }
            }
            "respcondition" => condition = Some(Condition::default()),
            "mattext" if question.is_some() && within("presentation") => {
                let html = element.attribute("texttype") == Some("text/html");
                let text = walk.text_of_open(MAX_TEXT_CHARS)?;
                let Some(asked) = question.as_mut() else {
                    continue;
                };
                let target = match label.as_deref() {
                    Some(ident) => asked
                        .choices
                        .iter_mut()
                        .rev()
                        .find(|(id, _)| id == ident)
                        .map(|(_, text)| text),
                    None if within("response_lid") => None,
                    None => Some(&mut asked.prompt),
                };
                if let Some(target) = target
                    && target.text.is_empty()
                {
                    *target = QuizText { text, html };
                }
                continue;
            }
            "varequal" if within("conditionvar") && !within("not") => {
                let ident = walk.text_of_open(256)?;
                if let Some(reading) = condition.as_mut() {
                    reading.idents.push(ident.trim().to_owned());
                }
                continue;
            }
            "setvar" if condition.is_some() => {
                let value = walk.text_of_open(64)?;
                let scores = value.trim().parse::<f64>().is_ok_and(|v| v > 0.0);
                let adds = element.attribute("action") != Some("Subtract");
                if let Some(reading) = condition.as_mut() {
                    reading.scores |= scores && adds;
                }
                continue;
            }
            _ => {}
        }
        path.push(element.name);
    }
}

/// Writes `quiz` as Markdown: `render(text)` writes a text of it (HTML read as the
/// reader reads a page, plain text escaped), and the answers of each question with
/// choices are hidden in a toggle.
pub(super) fn quiz_markdown(quiz: &Quiz, render: &dyn Fn(&QuizText) -> String) -> String {
    let mut blocks = Vec::new();
    for (number, question) in quiz.questions.iter().enumerate() {
        let prompt = render(&question.prompt);
        let prompt = if prompt.trim().is_empty() {
            "문항".to_owned()
        } else {
            prompt
        };
        blocks.push(format!("**{}.** {prompt}", number + 1));
        if question.choices.is_empty() {
            continue;
        }
        let mut list = Vec::with_capacity(question.choices.len());
        let mut answers = Vec::new();
        for (index, (ident, text)) in question.choices.iter().enumerate() {
            let letter = char::from(b'A' + u8::try_from(index % 26).unwrap_or(0));
            let shown = one_line(&render(text));
            list.push(format!("- {letter}. {shown}"));
            if question.correct.contains(ident) {
                answers.push(format!("{letter}. {shown}"));
            }
        }
        blocks.push(list.join("\n"));
        if !answers.is_empty() {
            blocks.push(format!(
                "<details>\n<summary>정답 보기</summary>\n\n{}\n\n</details>",
                answers.join("\n\n")
            ));
        }
    }
    blocks.join("\n\n")
}

/// A text written on one line: its lines joined by spaces.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const QUIZ: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<questestinterop xmlns="http://www.imsglobal.org/xsd/ims_qtiasiv1p2">
  <assessment ident="a1" title="퀴즈 1">
    <section ident="root_section">
      <item ident="q1" title="Q1">
        <presentation>
          <material><mattext texttype="text/html">&lt;p&gt;Which normal form removes &lt;b&gt;partial&lt;/b&gt; dependencies?&lt;/p&gt;</mattext></material>
          <response_lid ident="response1" rcardinality="Single"><render_choice>
            <response_label ident="c1"><material><mattext texttype="text/plain">1NF</mattext></material></response_label>
            <response_label ident="c2"><material><mattext texttype="text/plain">2NF</mattext></material></response_label>
            <response_label ident="c3"><material><mattext texttype="text/plain">3NF</mattext></material></response_label>
          </render_choice></response_lid>
        </presentation>
        <resprocessing><outcomes><decvar varname="SCORE"/></outcomes>
          <respcondition continue="No"><conditionvar><varequal respident="response1">c2</varequal></conditionvar><setvar action="Set" varname="SCORE">100</setvar></respcondition>
        </resprocessing>
      </item>
      <item ident="q2" title="Q2">
        <presentation><material><mattext texttype="text/plain">Pick the keys.</mattext></material>
          <response_lid ident="r2" rcardinality="Multiple"><render_choice>
            <response_label ident="k1"><material><mattext>id</mattext></material></response_label>
            <response_label ident="k2"><material><mattext>name</mattext></material></response_label>
          </render_choice></response_lid>
        </presentation>
        <resprocessing><respcondition><conditionvar><and><varequal respident="r2">k1</varequal><not><varequal respident="r2">k2</varequal></not></and></conditionvar><setvar varname="SCORE" action="Set">100</setvar></respcondition></resprocessing>
      </item>
    </section>
  </assessment>
</questestinterop>"#;

    #[test]
    fn reads_questions_choices_and_the_choices_that_score() {
        let quiz = read_quiz(QUIZ.as_bytes()).expect("a quiz");
        assert_eq!(quiz.title.as_deref(), Some("퀴즈 1"));
        assert_eq!(quiz.questions.len(), 2);
        let first = &quiz.questions[0];
        assert!(first.prompt.html);
        assert!(first.prompt.text.contains("<b>partial</b>"));
        assert_eq!(first.choices.len(), 3);
        assert_eq!(first.correct.iter().collect::<Vec<_>>(), ["c2"]);
        let second = &quiz.questions[1];
        assert_eq!(
            second.correct.iter().collect::<Vec<_>>(),
            ["k1"],
            "a choice under <not> is no answer"
        );
    }

    #[test]
    fn writes_numbered_questions_with_answers_in_a_toggle() {
        let quiz = read_quiz(QUIZ.as_bytes()).expect("a quiz");
        let markdown = quiz_markdown(&quiz, &|text: &QuizText| text.text.clone());
        assert!(markdown.starts_with("**1.** "));
        assert!(markdown.contains("- B. 2NF"));
        assert!(
            markdown.contains("<details>\n<summary>정답 보기</summary>\n\nB. 2NF\n\n</details>")
        );
        assert!(markdown.contains("**2.** Pick the keys."));
    }

    #[test]
    fn a_document_type_is_refused_and_questions_past_the_cap_are_counted() {
        let xxe = r#"<!DOCTYPE q [<!ENTITY e SYSTEM "file:///etc/passwd">]><questestinterop>&e;</questestinterop>"#;
        assert_eq!(read_quiz(xxe.as_bytes()), Err(XmlRefusal::DocumentType));
        let many = format!(
            "<questestinterop><assessment><section>{}</section></assessment></questestinterop>",
            "<item><presentation><material><mattext>q</mattext></material></presentation></item>"
                .repeat(MAX_QUESTIONS + 3)
        );
        let quiz = read_quiz(many.as_bytes()).expect("a quiz");
        assert_eq!(quiz.questions.len(), MAX_QUESTIONS);
        assert_eq!(quiz.left_out, 3);
    }
}
