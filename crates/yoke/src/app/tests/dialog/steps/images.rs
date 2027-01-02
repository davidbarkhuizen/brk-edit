//! Images in messages. `sees` is a model that takes them, and `small` and `big`
//! do not.

use tempfile::TempDir;
use yoke_llm::Details;
use yoke_tui::Taken;

use super::super::attached::outside;
use super::*;
use crate::attach::images::{file, halves, noise};
use crate::dialogs::{Content, Exchange};
use crate::export::{Export, Version, zone};

/// Files with images: `a.png`, which is made smaller, and `b.jpg`.
fn pictures() -> (TempDir, PathBuf) {
    let png = file(image::ImageFormat::Png, halves(2_560, 20));
    let jpeg = file(image::ImageFormat::Jpeg, halves(30, 20));
    outside(&[("a.png", png), ("b.jpg", jpeg)])
}

/// Something over 1 MB in base64. One can see through it, so it stays a PNG.
fn large() -> Vec<u8> {
    let mut image = noise(560, 560);
    image.get_pixel_mut(0, 0)[3] = 0;
    file(image::ImageFormat::Png, image)
}

/// A dialog with the model that takes images, once that is known.
fn sees() -> (Run, Receiver<Asked>) {
    let (mut run, asked) = workspace("tools = 'on'");
    run.uses("sees");
    (run, asked)
}

impl Asked {
    /// The text and the number of images in each message of the user.
    fn users(&self) -> Vec<(String, usize)> {
        let messages = self.json()["messages"].as_array().unwrap().clone();
        let users = messages.iter().filter(|m| m["role"] == "user");
        let user = |m: &Value| {
            let images = m["images"].as_array().map_or(0, Vec::len);
            (m["content"].as_str().unwrap().to_owned(), images)
        };
        users.map(user).collect()
    }
}

impl Run {
    fn uses(&mut self, model: &str) {
        self.app.use_model(model.into());
        self.knows();
    }

    /// Waits until the server has described the model.
    fn knows(&mut self) {
        self.until("details", |app| front(app).has_details());
    }

    fn attaches(&mut self, files: &[PathBuf]) {
        self.takes_files(files.to_vec());
        self.has_read();
    }

    fn copies_image(&mut self, width: usize, height: usize, pixels: Vec<u8>) {
        let number = self.asks_desktop();
        let image = Taken::Image {
            width,
            height,
            pixels,
        };
        self.takes(number, image);
    }

    fn exchanges(&self) -> &[Exchange] {
        front(&self.app).exchanges()
    }

    /// Saves the settings with this number.
    fn most_images(&mut self, megabytes: u32) {
        let text = self.file("config/llm.toml");
        let others = text.lines().filter(|line| !line.starts_with("image-mb"));
        let others: Vec<_> = others.collect();
        let text = format!("image-mb = {megabytes}\n{}", others.join("\n"));
        fs::write(self.path("config/llm.toml"), &text).unwrap();
        let common = crate::llm::check(&text).unwrap();
        self.app.llm_settings_saved(common);
        // Dialogs that have not begun read them again.
        self.knows();
    }
}

#[test]
fn images_go_with_their_message_and_it_says_which_is_which() {
    let (mut run, asked) = sees();
    let (_folder, place) = pictures();
    run.attaches(&[place.join("a.png"), run.path("a.txt"), place.join("b.jpg")]);
    let rows = run.sent(0);
    let start = "a.png image, 2560 × 20 → 2048 × 16, images 0.1 of 10 MB";
    assert!(rows[0].starts_with(start), "{rows:?}");
    assert!(
        rows[2].starts_with("b.jpg image, 30 × 20 → as an image, images 0.1 of 10 MB"),
        "{rows:?}"
    );
    run.send("which is red?");
    let first = run.next(&asked);
    let text = "a.png: image 1 of this message\n\na.txt:\n```\ntext\n```\n\n\
                b.jpg: image 2 of this message\n\nwhich is red?";
    assert_eq!(first.users(), [(text.into(), 2)]);
    let sent = first.json()["messages"][0].clone();
    let kept = run.exchanges()[0].images();
    let kept: Vec<_> = kept.map(|image| image.base64.to_string()).collect();
    assert_eq!(sent["images"], json!(kept));

    // What is found out meanwhile changes nothing for this question.
    first.call(&[READ]);
    let blind = Details::default();
    let number = front(&run.app).question();
    run.updates(Update::Details(number, blind));
    let second = run.next(&asked);
    assert_eq!(second.json()["messages"][0], sent);
    run.ends(second, "the left half");

    // The next question sends them again, in the same place.
    run.uses("sees");
    run.send("sure?");
    let third = run.next(&asked);
    assert_eq!(third.json()["messages"][0], sent);
    assert_eq!(third.users()[1], ("sure?".into(), 0));
    run.ends(third, "yes");
    let kinds = ["user", "image", "image", "step", "model", "user", "model"];
    assert_eq!(run.kinds(), kinds);
}

#[test]
fn the_messages_show_how_an_image_was_sent() {
    let (mut run, asked) = sees();
    let (_folder, place) = pictures();
    run.attaches(&[place.join("a.png")]);
    run.exchange(&asked, "which is red?", "none");
    run.shows("▸ attached: a.png (image, 1 KB)");
    run.click_on("▸ attached: a.png");
    run.shows("PNG, 2048 × 16");
    run.shows("a.png: image 1 of this message");
}

#[test]
fn a_model_gets_all_images_or_none() {
    let (mut run, asked) = sees();
    let (_folder, place) = pictures();
    let left_out = "[this model takes no images, so those of this dialog are not sent]";
    let count = |run: &mut Run| {
        let screen = run.screen_of(40).concat();
        screen.matches(left_out).count()
    };
    run.attaches(&[place.join("a.png")]);
    run.exchange(&asked, "one", "1");
    // The row follows the model.
    run.attaches(&[place.join("b.jpg")]);
    run.uses("small");
    let row = &run.sent(0)[0];
    assert!(
        row.starts_with("b.jpg image, 1 KB → not sent to small: no images"),
        "{row}"
    );
    run.send("two");
    let second = run.next(&asked);
    let text = |name: &str, text: &str| {
        let says = format!("{name} (image): this model cannot see it\n\n{text}");
        (says, 0)
    };
    assert_eq!(second.users(), [text("a.png", "one"), text("b.jpg", "two")]);
    run.ends(second, "2");
    run.shows("this model takes no images");
    run.exchange(&asked, "three", "3");
    run.shows("three");
    assert_eq!(count(&mut run), 1);
    // A later model sees all of them, also what was attached for another one.
    run.uses("sees");
    run.send("four");
    let images: Vec<_> = run.next(&asked).users().iter().map(|(_, n)| *n).collect();
    assert_eq!(images, [1, 1, 0, 0]);
    let takes: Vec<_> = run.exchanges().iter().map(|e| e.takes_images).collect();
    assert_eq!(takes, [Some(true), Some(false), Some(false), Some(true)]);
}

#[test]
fn a_dialog_without_images_asks_nothing_about_them() {
    let (mut run, asked) = dialog();
    let id = run.app.documents[0].id;
    run.app.use_model("sees".into());
    // The answer about the model is not there yet.
    run.send("one");
    let first = run.next(&asked);
    assert!(!first.body.contains("images"));
    assert!(run.app.index(id).is_some());
    assert_eq!(run.exchanges()[0].takes_images, None);
}

#[test]
fn nothing_is_sent_before_it_is_known_whether_the_model_takes_images() {
    let (mut run, asked) = dialog();
    let (_folder, place) = pictures();
    run.attaches(&[place.join("b.jpg")]);
    // The server is slow, and then it fails.
    run.app.use_model("sees".into());
    assert!(run.sent(0)[0].starts_with("b.jpg image, 1 KB → asking whether sees takes images"));
    run.send("one");
    assert_eq!(
        run.app.notice,
        "not sent: still asking whether sees takes images"
    );
    let number = front(&run.app).question();
    run.updates(Update::NoDetails(number - 1, "late".into()));
    assert!(run.sent(0)[0].contains("asking whether"));
    run.updates(Update::NoDetails(number, "cannot reach it".into()));
    let row = &run.sent(0)[0];
    assert!(
        row.starts_with("b.jpg image, 1 KB → sees could not be looked up. Enter tries again"),
        "{row}"
    );
    run.press("enter");
    assert_eq!(run.app.notice, "not sent: cannot reach it. Asking again");
    assert!(run.sent(0)[0].contains("asking whether"));
    assert_eq!((run.text(), run.exchanges().len()), ("one".into(), 0));
    run.knows();
    // An error does not make it forget what it knows.
    run.updates(Update::NoDetails(number, "cannot reach it".into()));
    assert!(run.sent(0)[0].contains("as an image"));
    run.press("enter");
    assert_eq!(run.next(&asked).users()[0].1, 1);
}

#[test]
fn images_survive_opening_the_dialog_again() {
    let (mut run, asked) = sees();
    let (_folder, place) = pictures();
    run.attaches(&[place.join("a.png"), place.join("b.jpg")]);
    run.exchange(&asked, "one", "1");
    let before = run.exchanges()[0].attached.clone();
    let file = run.dialog_file();
    run.app.run_command(Command::CloseTab);
    fs::remove_file(place.join("a.png")).unwrap();
    run.app.open_dialog(file);
    run.until("opened", |app| app.wait.is_none());
    assert_eq!(run.exchanges()[0].attached, before);
    run.knows();
    // Until the server answers, what was decided last counts, but only for the
    // same model.
    run.app.use_model("big".into());
    run.send("two");
    assert!(run.app.notice.contains("still asking whether big"));
    run.app.use_model("sees".into());
    run.press("enter");
    assert_eq!(run.next(&asked).users()[0].1, 2);
}

#[test]
fn a_copied_image_is_attached() {
    let (mut run, asked) = sees();
    let pixels = || halves_as_pixels(40, 20);
    run.typed("a");
    run.copies_image(40, 20, pixels());
    // It is made anew first.
    assert_eq!(run.sent(0), ["pasted image → reading …"]);
    run.press("enter");
    assert_eq!(run.app.notice, "still reading pasted image");
    // One that comes late is the same, and gets the next name.
    let number = run.asks_desktop();
    run.later(PASTE_WAIT);
    let image = Taken::Image {
        width: 40,
        height: 20,
        pixels: pixels(),
    };
    run.takes(number, image);
    run.has_read();
    let rows = run.sent(0);
    assert!(rows[0].starts_with("pasted image image, 40 × 20 → as an image"));
    assert!(rows[1].starts_with("pasted image 2 image, 40 × 20"));
    // It may be nowhere else, and it is no text for the box.
    assert!(run.app.document().modified());
    run.palette(Command::PutAttachment);
    assert_eq!(run.app.notice, "nothing that was pasted is attached");
    run.press("enter");
    let first = run.next(&asked);
    let text = "pasted image: image 1 of this message\n\n\
                pasted image 2: image 2 of this message\n\na";
    assert_eq!(first.users(), [(text.into(), 2)]);
    // If it comes back, closing still asks.
    first.fails();
    run.ended();
    assert_eq!(run.sent(0).len(), 2);
    run.press("ctrl+w");
    assert_eq!(run.question(), "The message was not sent.");
}

fn halves_as_pixels(width: u32, height: u32) -> Vec<u8> {
    image::DynamicImage::from(halves(width, height))
        .into_rgba8()
        .into_raw()
}

#[test]
fn a_copied_image_that_cannot_be_used_says_why() {
    let (mut run, _asked) = sees();
    let number = run.asks_desktop();
    run.takes(number, Taken::BadImage);
    let why = "not attached: the image in the clipboard cannot be read";
    assert_eq!(run.app.notice, why);
    run.copies_image(8_000, 5_001, Vec::new());
    run.has_read();
    let why = "not attached: pasted image has over 40 million pixels";
    assert_eq!(run.app.notice, why);
    run.copies_image(usize::MAX, 1, Vec::new());
    run.has_read();
    assert_eq!(run.app.notice, why);
    assert!(run.sent(0).is_empty());
    // Its row is gone before it is ready.
    run.app.notice.clear();
    run.copies_image(40, 20, halves_as_pixels(40, 20));
    run.app.remove_row(run.app.last_id);
    run.quiet();
    assert!(run.sent(0).is_empty() && run.app.notice.is_empty());
    // Ten are the most, as for anything else.
    for _ in 0..11 {
        run.app.notice.clear();
        run.copies_image(1, 1, vec![9; 4]);
    }
    assert_eq!(
        run.app.notice,
        "not attached: 10 are the most for a message"
    );
    run.has_read();
    assert_eq!(run.sent(0).len(), 10);
}

#[test]
fn a_damaged_image_is_only_a_name() {
    let (mut run, asked) = sees();
    let png = file(image::ImageFormat::Png, halves(30, 20));
    let (_folder, place) = outside(&[("a.png", &png[..50])]);
    run.attaches(&[place.join("a.png")]);
    let row = "a.png image, 1 KB → only name, type and size: the image cannot be read";
    assert!(run.sent(0)[0].starts_with(row), "{:?}", run.sent(0));
    run.send("one");
    let says = "a.png (image, 1 KB): yoke did not send the content. \
                The image cannot be read.\n\none";
    assert_eq!(run.next(&asked).users(), [(says.into(), 0)]);
}

#[test]
fn all_images_of_a_dialog_together_have_a_limit() {
    let (mut run, asked) = sees();
    let large = large();
    let small = file(image::ImageFormat::Png, halves(30, 20));
    let (_folder, place) = outside(&[("large.png", large), ("small.png", small)]);
    let (large, small) = (place.join("large.png"), place.join("small.png"));
    let over = |most| {
        format!("not attached: over {most} MB of images in this dialog (image-mb in llm.toml)")
    };
    run.most_images(1);
    run.uses("sees");
    run.attaches(std::slice::from_ref(&large));
    assert_eq!((run.app.notice.clone(), run.sent(0).len()), (over(1), 0));
    // A change counts from the next one.
    run.most_images(2);
    run.uses("sees");
    run.attaches(std::slice::from_ref(&large));
    let row = run.sent(0).remove(0);
    assert!(row.contains(" → as an image, images 1."), "{row}");
    assert!(row.contains(" of 2 MB"), "{row}");
    // Those that wait count, and so do those that were sent.
    run.attaches(std::slice::from_ref(&large));
    assert_eq!((run.app.notice.clone(), run.sent(0).len()), (over(2), 1));
    run.exchange(&asked, "one", "1");
    run.app.notice.clear();
    run.attaches(std::slice::from_ref(&large));
    assert_eq!((run.app.notice.clone(), run.sent(0).len()), (over(2), 0));
    // Also for a model that does not get them.
    run.uses("small");
    run.app.notice.clear();
    run.attaches(&[large]);
    assert_eq!((run.app.notice.clone(), run.sent(0).len()), (over(2), 0));
    // A lower limit takes nothing away, and is only about images.
    run.uses("sees");
    run.most_images(1);
    run.app.notice.clear();
    run.attaches(&[small, run.path("a.txt")]);
    assert_eq!((run.app.notice.clone(), run.sent(0).len()), (over(1), 1));
    run.send("two");
    assert_eq!(run.next(&asked).users()[0].1, 1);
}

#[test]
fn a_question_that_comes_back_does_not_count_its_images_twice() {
    let (mut run, asked) = sees();
    let png = large();
    let (_folder, place) = outside(&[("a.png", png)]);
    run.attaches(&[place.join("a.png")]);
    let row = run.sent(0);
    run.send("one");
    for _ in 0..2 {
        run.next(&asked).fails();
        run.ended();
        // The size it had before is not known any more.
        assert_eq!(
            run.sent(0)[0].split(" (in ").next(),
            row[0].split(" (in ").next()
        );
        run.press("enter");
    }
    assert_eq!(run.next(&asked).users().len(), 1);
}

#[test]
fn images_that_a_server_never_takes_come_back() {
    let (mut run, asked) = sees();
    run.app.pause = Duration::from_millis(1);
    let (_folder, place) = pictures();
    run.attaches(&[place.join("a.png")]);
    run.send("one");
    // It ends the connection without a word, as after a request that is too
    // large.
    for _ in 0..5 {
        drop(run.next(&asked));
    }
    run.ended();
    let hint = "(the images may be too large: see image-mb in llm.toml)";
    let Some(crate::dialogs::End::Failed(why)) = &run.exchanges()[0].end else {
        panic!("did not fail");
    };
    assert!(
        why.ends_with(&format!(", 5 times in a row {hint}")),
        "{why}"
    );
    run.quiet();
    assert!(asked.try_recv().is_err());
    assert_eq!((run.text(), run.sent(0).len()), ("one".into(), 1));
    assert!(run.sent(0)[0].starts_with("a.png image, 2048 × 16 → as an image"));
    // The reason is another one if a reply had begun, or nothing was sent.
    run.press("enter");
    for _ in 0..5 {
        run.next(&asked).reply("half");
    }
    run.ended();
    let end = format!("{:?}", run.exchanges()[1].end);
    assert!(
        end.contains("5 times in a row") && !end.contains("image-mb"),
        "{end}"
    );
    run.uses("small");
    run.press("enter");
    for _ in 0..7 {
        drop(run.next(&asked));
    }
    assert!(front(&run.app).is_replying());
}

#[test]
fn only_the_detail_as_html_shows_images() {
    let (mut run, asked) = sees();
    let png = file(image::ImageFormat::Png, halves(30, 20));
    let (_folder, place) = outside(&[("a\"><b>.png", png)]);
    run.attaches(&[place.join("a\"><b>.png")]);
    run.exchange(&asked, "one", "1");
    let attached = &run.exchanges()[0].attached[0];
    let Content::Image(image) = &attached.content else {
        panic!("no image");
    };
    let export = |version| Export::of(run.exchanges(), version, &zone());
    let (summary, detail) = (export(Version::Summary), export(Version::Detail));
    let html = detail.html();
    let shown = format!(
        "<img src=\"data:image/png;base64,{}\" alt=\"a&quot;&gt;&lt;b&gt;.png\">",
        image.base64
    );
    assert_eq!(
        (html.matches("<img").count(), html.matches(&shown).count()),
        (1, 1)
    );
    assert!(html.contains("default-src 'none'; style-src 'unsafe-inline'; img-src data:\""));
    assert!(!summary.html().contains("<img"));
    let row = "*Attached: `a\"><b>.png` (image, 1 KB";
    assert!(summary.markdown().contains(&format!("{row})*")));
    let markdown = detail.markdown();
    assert!(markdown.contains(&format!("{row}; image, not included)*")));
    assert!(!markdown.contains(&*image.base64));
}
