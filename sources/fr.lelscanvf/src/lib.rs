#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
	Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
	Result, Source, Viewer,
	alloc::{String, Vec, vec},
	helpers::uri::encode_uri_component,
	imports::{
		html::{Document, Element, ElementList},
		net::Request,
		std::current_date,
	},
	prelude::*,
};

const BASE_URL: &str = "https://www.lelscanfr.com";

const ENTRY_SELECTOR: &str = "div#card-real, .ls-card";
const NEXT_PAGE_SELECTOR: &str = "ul.pagination > li:last-child:not(.pagination-disabled)";

/// Prevents an endless loop if the pagination of the site changes.
const MAX_CHAPTER_PAGES: i32 = 100;

struct LelscanVf;

/// The slugs of the series and the chapter from a url, e.g. "/manga/series/12".
fn slugs(url: &str) -> Option<(&str, Option<&str>)> {
	let path = url.split_once("/manga/")?.1.split(['?', '#']).next()?;
	let mut slugs = path.split('/').filter(|slug| !slug.is_empty());
	Some((slugs.next()?, slugs.next()))
}

fn get_html(url: &str) -> Result<Document> {
	Ok(Request::get(url)?
		.header("Referer", &format!("{BASE_URL}/"))
		.html()?)
}

fn image_url(image: &Element) -> Option<String> {
	if let Some(sources) = image.attr("srcset").filter(|sources| !sources.is_empty()) {
		return sources.split(' ').next().map(|url| {
			if url.starts_with('/') {
				format!("{BASE_URL}{url}")
			} else {
				url.into()
			}
		});
	}
	[
		"abs:data-cfsrc",
		"abs:data-src",
		"abs:data-lazy-src",
		"abs:src",
	]
	.iter()
	.find_map(|name| image.attr(name).filter(|url| !url.is_empty()))
}

fn parse_entries(html: &Document) -> Vec<Manga> {
	let mut entries: Vec<Manga> = Vec::new();
	add_entries(html.select(ENTRY_SELECTOR), &mut entries);
	entries
}

fn add_entries(elements: Option<ElementList>, entries: &mut Vec<Manga>) {
	for element in elements.into_iter().flatten() {
		let Some(url) = element.select_first("a").and_then(|link| link.attr("href")) else {
			continue;
		};
		if let Some((slug, _)) = slugs(&url)
			&& let Some(title) = element
				.select_first(".text-sm, .ls-title")
				.and_then(|title| title.text())
			&& !entries.iter().any(|entry| entry.key == slug)
		{
			entries.push(Manga {
				key: slug.into(),
				title,
				cover: element
					.select_first("img")
					.and_then(|image| image_url(&image)),
				..Default::default()
			});
		}
	}
}

/// The entries with new chapters, since the home page also has other sections.
fn parse_latest(html: &Document) -> Vec<Manga> {
	let mut entries: Vec<Manga> = Vec::new();
	for section in html.select("section").into_iter().flatten() {
		let is_latest = section.select_first("#ls-latest-title").is_some()
			|| section.select("h2").is_some_and(|mut titles| {
				titles.any(|title| {
					title
						.text()
						.is_some_and(|text| text.to_lowercase().contains("chapitres récents"))
				})
			});
		if is_latest {
			add_entries(section.select(ENTRY_SELECTOR), &mut entries);
		}
	}
	entries
}

fn get_catalogue(params: &str, page: i32) -> Result<MangaPageResult> {
	let html = get_html(&format!("{BASE_URL}/manga?page={page}{params}"))?;
	Ok(MangaPageResult {
		entries: parse_entries(&html),
		has_next_page: html.select_first(NEXT_PAGE_SELECTOR).is_some(),
	})
}

/// The value with one of the given labels in the details of a series.
fn info_value(html: &Document, labels: &[&str]) -> Option<String> {
	html.select("p")?.find_map(|row| {
		let value = row.select_first("span.capitalize")?.text()?;
		let label = row.select_first("span")?.text()?;
		let value = value.trim();
		(labels.iter().any(|name| label.contains(name)) && !value.is_empty() && value != "-")
			.then(|| value.into())
	})
}

fn parse_details(html: &Document, manga: &mut Manga) {
	const DETAILS: &str = "main > section > div";
	if let Some(title) = html
		.select_first(format!("{DETAILS} div.flex > h1, {DETAILS} div.flex > h2"))
		.and_then(|title| title.own_text())
		.filter(|title| !title.is_empty())
	{
		manga.title = title;
	}
	if let Some(cover) = html
		.select_first(format!("{DETAILS} div.relative img"))
		.and_then(|image| image_url(&image))
	{
		manga.cover = Some(cover);
	}
	manga.description = html
		.select_first("p#description")
		.and_then(|description| description.text());
	manga.url = Some(format!("{BASE_URL}/manga/{}", manga.key));
	manga.authors = info_value(html, &["Auteur", "Author"]).map(|name| vec![name]);
	manga.artists = info_value(html, &["Artiste", "Artist"]).map(|name| vec![name]);

	let status = info_value(html, &["Statut", "Status"])
		.unwrap_or_default()
		.to_lowercase();
	let has_status = |names: &[&str]| names.iter().any(|name| status.contains(name));
	manga.status = if has_status(&["en cours", "ongoing"]) {
		MangaStatus::Ongoing
	} else if has_status(&["terminé", "completed"]) {
		MangaStatus::Completed
	} else if has_status(&["pause", "hiatus"]) {
		MangaStatus::Hiatus
	} else if has_status(&["abandonné", "annulé", "dropped", "cancelled"]) {
		MangaStatus::Cancelled
	} else {
		MangaStatus::Unknown
	};

	let kind = info_value(html, &["Type"])
		.unwrap_or_default()
		.to_lowercase();
	manga.viewer = match kind.as_str() {
		"manhwa" | "manhua" | "webtoon" => Viewer::Webtoon,
		"manga" => Viewer::RightToLeft,
		_ => Viewer::Unknown,
	};

	let tags: Vec<String> = html
		.select(format!("{DETAILS} div.flex > a.inline-block"))
		.map(|tags| tags.filter_map(|tag| tag.text()).collect())
		.unwrap_or_default();
	let has_tag = |names: &[&str]| {
		tags.iter()
			.any(|tag| names.contains(&tag.to_lowercase().as_str()))
	};
	manga.content_rating = if has_tag(&["hentai", "adulte", "adult", "smut"]) {
		ContentRating::NSFW
	} else if has_tag(&["ecchi", "mature"]) {
		ContentRating::Suggestive
	} else {
		ContentRating::Safe
	};
	manga.tags = (!tags.is_empty()).then_some(tags);
}

/// The first number of a text, e.g. 12.5 for "Chapitre 12.5: Titre".
fn first_number(text: &str) -> Option<f32> {
	let start = text.find(|character: char| character.is_ascii_digit())?;
	let number = text[start..]
		.split(|character: char| {
			!character.is_ascii_digit() && character != '.' && character != ','
		})
		.next()?;
	number
		.trim_end_matches(['.', ','])
		.replace(',', ".")
		.parse()
		.ok()
}

/// The time of a date relative to the given one, e.g. "il y a 3 jours".
fn parse_relative_date(text: &str, now: i64) -> Option<i64> {
	const DAY: i64 = 24 * 60 * 60;
	let text = text.to_lowercase();
	// "mois" has to be before "min", and "mins" has to be before "semaine"
	let units = [
		("mois", 30 * DAY),
		("month", 30 * DAY),
		("semaine", 7 * DAY),
		("week", 7 * DAY),
		("jour", DAY),
		("day", DAY),
		("heure", 60 * 60),
		("hour", 60 * 60),
		("min", 60),
		("sec", 1),
		("an", 365 * DAY),
		("year", 365 * DAY),
	];
	let number = text.split(' ').find_map(|word| word.parse::<i64>().ok())?;
	let unit = units.iter().find(|(name, _)| text.contains(name))?.1;
	Some(now - number * unit)
}

fn parse_chapters(html: &Document, now: i64) -> Vec<Chapter> {
	html.select("div#chapters-list > a[href]")
		.map(|links| {
			links
				.filter_map(|link| {
					let url = link.attr("abs:href")?;
					let name = link
						.select_first("#item-title, span")
						.and_then(|name| name.own_text())
						.unwrap_or_default();
					let name = name.trim();
					let chapter_number = first_number(name);
					// names are usually only the number
					let title = match name.split_once([':', '-']) {
						Some((_, title)) if chapter_number.is_some() => title.trim(),
						_ if chapter_number.is_some() => "",
						_ => name,
					};
					Some(Chapter {
						key: slugs(&url)?.1?.into(),
						title: (!title.is_empty()).then(|| title.into()),
						chapter_number,
						date_uploaded: link
							.select_first("span.text-gray-500")
							.and_then(|date| date.text())
							.and_then(|date| parse_relative_date(&date, now)),
						url: Some(url),
						..Default::default()
					})
				})
				.collect()
		})
		.unwrap_or_default()
}

fn parse_pages(html: &Document) -> Vec<Page> {
	html.select("div#chapter-container > img")
		.map(|images| {
			images
				.filter_map(|image| {
					Some(Page {
						content: PageContent::url(image_url(&image)?),
						..Default::default()
					})
				})
				.collect()
		})
		.unwrap_or_default()
}

impl Source for LelscanVf {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		_filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		match query.filter(|query| !query.is_empty()) {
			Some(query) => get_catalogue(
				&format!("&title={}", encode_uri_component(query.trim())),
				page,
			),
			None => get_catalogue("", page),
		}
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let url = format!("{BASE_URL}/manga/{}", manga.key);
		let mut html = get_html(&url)?;
		if needs_details {
			parse_details(&html, &mut manga);
		}
		if needs_chapters {
			let now = current_date();
			let mut chapters = parse_chapters(&html, now);
			for page in 2..=MAX_CHAPTER_PAGES {
				if html.select_first(NEXT_PAGE_SELECTOR).is_none() {
					break;
				}
				html = get_html(&format!("{url}?page={page}"))?;
				let next = parse_chapters(&html, now);
				if next.is_empty() {
					break;
				}
				chapters.extend(next);
			}
			manga.chapters = Some(chapters);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let html = get_html(&format!("{BASE_URL}/manga/{}/{}", manga.key, chapter.key))?;
		Ok(parse_pages(&html))
	}
}

impl ListingProvider for LelscanVf {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if listing.id == "populaire" {
			return get_catalogue("", page);
		}
		let html = get_html(&format!("{BASE_URL}/?page={page}"))?;
		Ok(MangaPageResult {
			entries: parse_latest(&html),
			// the first page doesn't always have a pagination
			has_next_page: page == 1 || html.select_first(NEXT_PAGE_SELECTOR).is_some(),
		})
	}
}

impl ImageRequestProvider for LelscanVf {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for LelscanVf {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(slugs(&url).map(|(series, chapter)| match chapter {
			Some(chapter) => DeepLinkResult::Chapter {
				manga_key: series.into(),
				key: chapter.into(),
			},
			None => DeepLinkResult::Manga { key: series.into() },
		}))
	}
}

register_source!(
	LelscanVf,
	ListingProvider,
	ImageRequestProvider,
	DeepLinkHandler
);

// The protection of the site refuses the test runner, so these use pages with the same structure.
#[cfg(test)]
mod tests {
	use super::*;
	use aidoku::imports::html::Html;
	use aidoku_test::aidoku_test;

	fn parse(html: &str) -> Document {
		Html::parse_with_url(html, BASE_URL).unwrap()
	}

	#[aidoku_test]
	fn entries() {
		let html = parse(
			r#"<section><h2>Chapitres récents</h2>
			<div id="card-real"><a href="https://www.lelscanfr.com/manga/first"><img data-src="/a.jpg"></a>
			<h2 class="text-sm">First</h2></div>
			<div id="card-real"><a href="/manga/first/12"></a><h2 class="text-sm">First</h2></div></section>
			<section class="ls-section"><h2 id="ls-latest-title"></h2><div class="ls-card">
			<a href="/manga/second"><img srcset="https://site/b.jpg 1x"></a><p class="ls-title">Second</p></div></section>"#,
		);
		let entries = parse_latest(&html);
		assert_eq!(entries.len(), 2);
		assert_eq!(entries[0].key, "first");
		assert_eq!(
			entries[0].cover.as_deref(),
			Some("https://www.lelscanfr.com/a.jpg")
		);
		assert_eq!(entries[1].title, "Second");
		assert_eq!(entries[1].cover.as_deref(), Some("https://site/b.jpg"));
	}

	#[aidoku_test]
	fn details_and_chapters() {
		let html = parse(
			r#"<main><section><div><div class="relative"><img src="/cover.jpg"></div>
			<div class="flex"><h1>Title</h1></div>
			<div class="flex"><a class="inline-block">Action</a><a class="inline-block">Ecchi</a></div>
			<div><p id="description">Text</p></div>
			<div id="buttons"></div><div class="hidden">
			<p><span>Statut</span><span class="capitalize">En cours</span></p>
			<p><span>Type</span><span class="capitalize">Manhwa</span></p>
			<p><span>Auteur</span><span class="capitalize">Someone</span></p>
			<p><span>Artiste</span><span class="capitalize">-</span></p></div>
			</div></section></main>
			<div id="chapters-list"><a href="/manga/title/12.5"><span id="item-title">Chapitre 12.5</span>
			<span class="text-gray-500">il y a 3 jours</span></a>
			<a href="/manga/title/extra"><span>Bonus</span></a></div>"#,
		);
		let mut manga = Manga::default();
		parse_details(&html, &mut manga);
		assert_eq!(manga.title, "Title");
		assert_eq!(
			manga.cover.as_deref(),
			Some("https://www.lelscanfr.com/cover.jpg")
		);
		assert_eq!(manga.description.as_deref(), Some("Text"));
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.viewer, Viewer::Webtoon);
		assert_eq!(manga.content_rating, ContentRating::Suggestive);
		assert_eq!(manga.authors, Some(vec!["Someone".into()]));
		assert_eq!(manga.artists, None);

		let chapters = parse_chapters(&html, 1_000_000);
		assert_eq!(chapters.len(), 2);
		assert_eq!(chapters[0].key, "12.5");
		assert_eq!(chapters[0].chapter_number, Some(12.5));
		assert_eq!(chapters[0].title, None);
		assert_eq!(chapters[0].date_uploaded, Some(1_000_000 - 3 * 86400));
		assert_eq!(chapters[1].title.as_deref(), Some("Bonus"));
	}

	#[aidoku_test]
	fn pages_and_dates() {
		let html =
			parse(r#"<div id="chapter-container"><img data-src="/1.jpg"><img src="/2.jpg"></div>"#);
		assert_eq!(parse_pages(&html).len(), 2);
		assert_eq!(
			parse_relative_date("il y a 2 mois", 0),
			Some(-2 * 30 * 86400)
		);
		assert_eq!(parse_relative_date("il y a 5 min", 0), Some(-300));
		assert_eq!(parse_relative_date("il y a 1 an", 0), Some(-365 * 86400));
		assert_eq!(
			parse_relative_date("il y a 2 semaines", 0),
			Some(-14 * 86400)
		);
	}
}
