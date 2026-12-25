use super::*;
use serde_json::json;

const NOW: i64 = 1_798_000_000;

fn one(xml: &str) -> Vec<Item> {
    parse(xml, &[], NOW).expect("es un feed")
}

#[test]
fn it_reads_rss_with_cdata_entities_and_nested_media() {
    let items = one(r#"<?xml version="1.0"?><!DOCTYPE rss><rss version="2.0"><channel><title>El canal</title><link>https://a.test</link>
      <image><title>logo</title></image>
      <item><title><![CDATA[Suben 5 > 3 & "más" <b>hoy</b>]]></title><link>https://a.test/1?x=1&amp;y=2</link>
        <description>&lt;p&gt;Un &lt;a href="x"&gt;texto&lt;/a&gt;&lt;/p&gt;&lt;p&gt;ma&amp;ntilde;ana&lt;/p&gt;</description>
        <media:content url="https://a.test/i.jpg"><media:title>una foto</media:title><media:description>pie</media:description></media:content>
        <pubDate>Wed, 23 Dec 2026 01:08:35 GMT</pubDate></item>
      <item><title>Vieja</title><link>https://a.test/2</link><pubDate>Tue, 22 Dec 2026 20:08:35 -0300</pubDate></item></channel></rss>"#);
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].title.as_str(), items[0].url.as_str(), items[0].summary.as_str()), ("Suben 5 > 3 & \"más\" hoy", "https://a.test/1?x=1&y=2", "Un texto mañana"));
    assert_eq!(items[0].published - items[1].published, 2 * 3600);
}

#[test]
fn it_reads_rdf_and_atom() {
    let rdf = one(r#"<rdf:RDF xmlns:rdf="x"><channel rdf:about="y"><items><rdf:li resource="z"/></items></channel>
      <item rdf:about="https://d.test/1"><title>Hola</title><link>https://d.test/1</link><dc:date>2026-12-22T17:54:35Z</dc:date></item></rdf:RDF>"#);
    assert_eq!((rdf[0].title.as_str(), rdf[0].published), ("Hola", parse_date("Tue, 22 Dec 2026 17:54:35 GMT").unwrap()));
    let atom = one(r#"<feed xmlns="x"><title>V</title><entry><author><name>Alguien</name></author><title type="html">It&#8217;s here</title>
      <link rel="self" href="https://v.test/self"/><link rel="alternate" type="text/html" href="https://v.test/1"/>
      <published>2026-12-22T17:54:35-05:00</published><updated>2026-12-23T00:00:00Z</updated><summary type="html"><![CDATA[<p>Corto</p>]]></summary></entry></feed>"#);
    assert_eq!((atom[0].title.as_str(), atom[0].url.as_str(), atom[0].summary.as_str()), ("It’s here", "https://v.test/1", "Corto"));
    assert_eq!(atom[0].published, parse_date("2026-12-22T22:54:35Z").unwrap());
}

#[test]
fn it_refuses_what_is_not_a_feed_or_not_web() {
    assert!(parse("<html><body><item>x</item></body></html>", &[], NOW).is_none());
    assert!(parse("", &[], NOW).is_none());
    for link in ["file:///C:/Windows/System32/calc.exe", "javascript:alert(1)", "ms-settings:", "", "https://", "//a.test/1", "https://a.test/\"x", "C:\\x.exe"] {
        assert!(one(&format!("<rss><item><title>t</title><link>{link}</link></item></rss>")).is_empty(), "{link}");
    }
    assert!(one("<rss><item><title> <b></b> </title><link>https://a.test/1</link></item></rss>").is_empty());
}

#[test]
fn dates_are_read_in_every_form_and_never_from_the_future() {
    let base = 1_798_024_115;
    for text in ["Wed, 23 Dec 2026 11:08:35 GMT", "23 Dec 2026 11:08:35 +0000", "Wed, 23 Dec 2026 06:08:35 EST", "Wed, 23 Dec 2026 08:08:35 -0300", "2026-12-23T11:08:35Z", "2026-12-23T11:08:35.123Z", "2026-12-23T08:08:35-03:00", "2026-12-23T16:38:35+05:30"] {
        assert_eq!(parse_date(text), Some(base), "{text}");
    }
    assert_eq!(parse_date("2026-12-23"), Some(base - 11 * 3600 - 8 * 60 - 35));
    for bad in ["", "hoy", "2026-13-01T00:00:00Z", "2026-02-30", "Wed, 99 Dec 2026 01:01:01 GMT", "2026-12-23T25:00:00Z", "ñandú 2026", "1 dé 2026 1:1", "2026-12-23Tñ", "99999999999999999999 Dec 2026 1:1 GMT", "2026-12-23T11:08:35+ñ"] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
    let dated = |date: &str, before: &[Item]| parse(&format!("<rss><item><title>t</title><link>https://a.test/1</link><pubDate>{date}</pubDate></item></rss>"), before, NOW).unwrap()[0].published;
    assert_eq!(dated("Wed, 23 Dec 2099 11:08:35 GMT", &[]), NOW);
    assert_eq!(dated("", &[]), NOW);
    let known = Item { url: "https://a.test/1".into(), published: NOW - 500, ..Default::default() };
    assert_eq!(dated("", &[known]), NOW - 500, "sin fecha no rejuvenece en cada descarga");
}

#[test]
fn text_is_one_clean_line_cut_between_words() {
    assert_eq!(plain("a\n\t b&nbsp;c<br/>d &unknown; &#x1F600; &#0; 3 < 5 &", 100), "a b c d &unknown; 😀 3 < 5 &");
    assert_eq!(plain("fin\u{202E}exe.gpj\u{200B}", 100), "finexe.gpj");
    let long = plain(&"ñandú 😀 ".repeat(100), 200);
    assert!(long.chars().count() <= 201 && long.ends_with('…') && !long.contains(" …"), "{long}");
    assert_eq!(plain(&"é".repeat(300), 200).chars().count(), 201);
}

// Cortado o ensuciado en cualquier byte, el lector sigue vivo.
#[test]
fn broken_feeds_never_panic() {
    let feed = "<rss><channel><item><title><![CDATA[Ñandú &amp; €]]></title><link rel='x' href=\"https://a.test/ñ\">https://a.test/1</link><description>&lt;b&gt;é&#233;&ntilde;ñññññ&amp</description><pubDate>Wed, 23 Dec 2026 01:08:35 GMT</pubDate></item></channel></rss>";
    for (cut, _) in feed.char_indices() {
        let _ = parse(&feed[..cut], &[], NOW);
        let _ = parse(&format!("<rss><item>{}", &feed[cut..]), &[], NOW);
        for noise in ["<", ">", "&", "\"", "ñ", "</", "<!--", "<![CDATA["] {
            let _ = parse(&format!("{}{noise}{}", &feed[..cut], &feed[cut..]), &[], NOW);
        }
    }
    assert_eq!(one("<rss><item><title>uno</title><link>https://a.test/1</link><item><title>dos</title><link>https://a.test/2</link></item></rss>").len(), 2);
}

#[test]
fn a_huge_feed_is_quick_and_bounded() {
    let mut xml = "<rss>".to_string();
    for n in 0..20_000 {
        xml += &format!("<item><title>Nota {n}</title><link>https://a.test/{n}</link><description>&amp;&amp;<b>x</b></description></item>");
    }
    let start = std::time::Instant::now();
    assert_eq!(one(&xml).len(), PER_FEED);
    assert_eq!(one(&format!("<rss><item><title>{}</title><link>https://a.test/1</link></item></rss>", "<".repeat(200_000))).len(), 0);
    assert_eq!(one(&format!("<rss><item><title>{}</title><link>https://a.test/1</link></item></rss>", "&lt;a ".repeat(200_000))).len(), 1);
    assert_eq!(one(&format!("<rss><item><title><![CDATA[{}]]></title><link>https://a.test/1</link></item></rss>", "<a ".repeat(200_000))).len(), 1);
    assert_eq!(one(&format!("<rss><item><title>{}x</title><link>https://a.test/1</link></item></rss>", "&amp;lt;".repeat(100_000))).len(), 1);
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

#[test]
fn a_repeated_field_keeps_the_first_and_atom_falls_back_to_updated() {
    let twice = r#"<rss><item><title>Uno</title><title>Dos</title><link>https://a.test/1</link><link>https://a.test/2</link>
        <pubDate>Tue, 22 Dec 2026 17:54:35 GMT</pubDate><dc:date>2026-12-22T17:54:35Z</dc:date></item></rss>"#;
    let atom = r#"<feed><entry><title>Uno</title><link href="https://a.test/1"/><updated>2026-12-22T17:54:35Z</updated></entry></feed>"#;
    for body in [twice, atom] {
        let one = &parse(body, &[], NOW).unwrap()[0];
        assert_eq!((one.title.as_str(), one.url.as_str(), Some(one.published)), ("Uno", "https://a.test/1", parse_date("2026-12-22T17:54:35Z")));
        assert!(one.published < NOW);
    }
}

fn item(url: &str, title: &str, age: i64) -> Item {
    Item { url: url.into(), title: title.into(), published: NOW - age, ..Default::default() }
}

#[test]
fn the_list_is_ordered_filtered_and_without_repeats() {
    let sources = catalog(&json!(null));
    let feed = |items| Feed { items, ..Default::default() };
    let feeds = HashMap::from([
        ("bbc-world".to_string(), feed(vec![item("https://z/3", "tres", 90), item("https://a/1", "Uno", 600), item("https://a/2", "Dos", 100), item("https://a/9", "Vieja", MAX_AGE)])),
        ("guardian-world".to_string(), feed(vec![item("https://b/1", "UNO", 50), item("https://b/3", "Tres", 5)])),
        ("bbc-tech".to_string(), feed(vec![item("https://a/2", "Dos otra vez", 100), item("https://t/1", "Chip", 10)])),
        ("clarin".to_string(), feed(vec![item("https://c/1", "Local", 1)])),
    ]);
    let read = HashSet::from(["https://b/3".to_string()]);
    let titles = |scope: &str, topic, unread| select(&feeds, &sources, scope, topic, unread, &read, NOW).into_iter().map(|e| e.item.title).collect::<Vec<_>>();
    assert_eq!(titles(GLOBAL, None, false), ["Tres", "Chip", "UNO", "Dos"]);
    assert_eq!(titles(GLOBAL, None, true), ["Chip", "UNO", "Dos"]);
    assert_eq!(titles(GLOBAL, Some(Topic::Tech), false), ["Chip", "Dos otra vez"]);
    assert_eq!(titles("AR", None, false), ["Local"]);
    let entry = &select(&feeds, &sources, GLOBAL, None, false, &read, NOW)[0];
    assert_eq!((entry.source.as_str(), entry.read), ("Guardian", true));
}

#[test]
fn the_catalog_is_valid_and_the_user_adds_changes_and_turns_off() {
    let shipped: Vec<Value> = serde_json::from_str(include_str!("news_sources.json")).unwrap();
    let all = catalog(&json!(null));
    assert_eq!(all.len(), shipped.len());
    assert_eq!(all.iter().map(|s| &s.id).collect::<HashSet<_>>().len(), all.len());
    let own = json!({"sources": [
        {"id": "clarin", "enabled": false}, {"id": "infobae", "name": "Info"},
        {"id": "mia", "name": "Mía", "url": "https://m.test/rss", "scope": "UY", "topic": "local"},
        {"id": "minus", "name": "m", "url": "https://m.test/rss2", "scope": "ar", "topic": "local"},
        {"id": "http", "name": "x", "url": "http://m.test/rss", "scope": "UY", "topic": "local"},
        {"id": "file", "name": "x", "url": "file:///c:/x", "scope": "UY", "topic": "local"},
        {"id": "rota", "name": "x"}, {"name": "sin id"}, 7, null]});
    let mine = catalog(&own);
    assert_eq!(mine.len(), all.len() + 1);
    assert!(!mine.iter().any(|s| s.id == "clarin") && mine.iter().any(|s| s.name == "Info" && s.url.contains("infobae")));
    assert_eq!(scopes(&mine, Some("AR")), ["INT", "AR", "UY"]);
    assert_eq!(scopes(&all, Some("BR")), ["INT"]);
    assert_eq!(scopes(&all, None), ["INT"]);
    for odd in [json!([]), json!("x"), json!({"sources": {}}), json!({"sources": "x"})] {
        assert_eq!(catalog(&odd).len(), all.len());
    }
    assert_eq!(topics(&all, "AR"), [Topic::Local, Topic::Business, Topic::Sports]);
    assert_eq!((country_code("ar").as_deref(), country_code("419"), country_code("")), (Some("AR"), None, None));
}

#[test]
fn a_source_waits_its_turn_and_longer_after_each_failure() {
    let feed = |failures, tried| Feed { failures, tried, ..Default::default() };
    assert!(Feed::default().due(NOW, false));
    assert!(!feed(0, NOW - 599).due(NOW, false) && feed(0, NOW - 600).due(NOW, false));
    assert!(!feed(1, NOW - 119).due(NOW, false) && feed(1, NOW - 120).due(NOW, false));
    assert!(!feed(30, NOW - 3599).due(NOW, false) && feed(30, NOW - 3600).due(NOW, false));
    assert!(!feed(9, NOW - 29).due(NOW, true) && feed(9, NOW - 30).due(NOW, true));
    assert!(feed(0, NOW + 5000).due(NOW, false), "un reloj que se atrasó no la frena");
}

#[test]
fn each_note_takes_the_picture_that_covers_the_thumbnail() {
    let feed = |body: &str| format!("<rss><channel><item><title>t</title><link>https://a.test/1</link>{body}</item></channel></rss>");
    let image = |body: &str| parse(&feed(body), &[], 0).unwrap()[0].image.clone().unwrap();
    assert_eq!(image(r#"<media:content width="140" url="https://i.test/s.jpg"/><media:content width="700" url="https://i.test/l.jpg?a=1&amp;b=2"><media:credit>x</media:credit></media:content><media:content width="460" url="https://i.test/m.jpg"/>"#), "https://i.test/l.jpg?a=1&b=2");
    assert_eq!(image(r#"<media:thumbnail width="240" url="https://ichef.bbci.co.uk/ace/standard/240/x/y.jpg"/>"#), "https://ichef.bbci.co.uk/ace/standard/624/x/y.jpg");
    assert_eq!(image(r#"<enclosure type="audio/mpeg" url="https://i.test/a.mp3"/><enclosure type="image/jpeg" url="https://i.test/e.jpg"/>"#), "https://i.test/e.jpg");
    assert_eq!(image(r#"<description><![CDATA[<img src="https://t.test/p.gif" width="1" height="1"><img src="https://i.test/d.jpg">]]></description>"#), "https://i.test/d.jpg");
    assert_eq!(image(r#"<content:encoded>&lt;img src="https://i.test/c.png"&gt;</content:encoded>"#), "https://i.test/c.png");
    assert_eq!(image(r#"<enclosure type="image/jpeg" url="http://i.test/plain.jpg"/>"#), "", "sin HTTPS no se baja");
}
