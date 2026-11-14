use super::*;

fn payload(url: &str, license: &str) -> Json {
    crate::json::parse(&format!(
        r#"{{"query":{{"pages":[{{"title":"File:An example.png","imageinfo":[{{"url":"{url}","mime":"image/png","size":100,"extmetadata":{{"Artist":{{"value":"<a href='x'>Author &amp; Co.</a>"}},"LicenseShortName":{{"value":"CC BY-SA 4.0"}},"LicenseUrl":{{"value":"{license}"}}}}}}]}}]}}}}"#
    )).unwrap()
}

#[test]
fn accepts_only_a_single_licensed_commons_raster_with_bounded_filename() {
    let url = "https://upload.wikimedia.org/wikipedia/commons/3/34/An_example.png";
    let license = "https://creativecommons.org/licenses/by-sa/4.0/";
    let json = payload(url, license);
    let (credit, download, format, size) = details(&json).unwrap();
    assert_eq!(credit.author, "Author & Co.");
    assert_eq!(
        credit.source,
        "https://commons.wikimedia.org/wiki/File:An%20example.png"
    );
    assert_eq!((download, format, size), (url, "png", Some(100)));
    assert_eq!(
        media_url(&format!("{url}?utm_source=commons.wikimedia.org"), UPLOADS),
        Some(url)
    );
    let thumb = "https://thumb.wikimedia.org/wikipedia/commons/thumb/3/34/An_example.png/960px-An_example.png";
    assert_eq!(media_url(thumb, THUMBNAILS), Some(thumb));
    assert!(
        details(&payload(
            "https://upload.wikimedia.org.example/wikipedia/commons/x",
            license
        ))
        .is_none()
    );
    assert!(
        details(&payload(
            url,
            "https://creativecommons.org/licenses/by-nc/4.0/"
        ))
        .is_none()
    );
    assert!(!valid_filename("one.png|two.jpg"));
    assert!(!valid_filename("../portrait.png"));
}

#[test]
fn commons_public_domain_without_license_url_links_to_file_terms() {
    let json = r#"{"query":{"pages":[{"title":"File:Black Sabbath (1970) (cropped).jpg","imageinfo":[{"size":41600,"url":"https://upload.wikimedia.org/wikipedia/commons/7/7d/Black_Sabbath_%281970%29_%28cropped%29.jpg","mime":"image/jpeg","extmetadata":{"Artist":{"value":"Vertigo Records"},"LicenseShortName":{"value":"Public domain"},"Copyrighted":{"value":"False"},"License":{"value":"pd"}}}]}]}}"#;
    let (credit, _, _, _) = details(&crate::json::parse(json).unwrap()).unwrap();
    assert_eq!(credit.author, "Vertigo Records");
    assert_eq!(credit.license, "Public domain");
    assert_eq!(credit.license_url, format!("{}#Licensing", credit.source));
    for invalid in [
        json.replace(r#""value":"False""#, r#""value":"True""#),
        json.replace(r#""value":"pd""#, r#""value":"unknown""#),
    ] {
        assert!(details(&crate::json::parse(&invalid).unwrap()).is_none());
    }
}

#[test]
fn publishes_portrait_and_attribution_together_and_keeps_the_first_import() {
    let directory =
        std::env::temp_dir().join(format!("aede-contributor-portrait-{}", std::process::id()));
    let _ = fs::remove_dir_all(&directory);
    let mbid = "1a7a89e8-d3f3-4b39-97d8-63156a6ca88c";
    let url = "https://upload.wikimedia.org/wikipedia/commons/3/34/An_example.png";
    let json = payload(url, "https://creativecommons.org/licenses/by-sa/4.0/");
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 1, 1);
    encoder.set_color(png::ColorType::Grayscale);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[7])
        .unwrap();
    let download = Download {
        attribution: details(&json).unwrap().0,
        bytes: png,
    };
    assert!(download.publish(&directory, mbid).unwrap());
    assert!(!download.publish(&directory, mbid).unwrap());
    assert_eq!(
        attribution(&directory, mbid).unwrap().title,
        "An example.png"
    );
    assert_eq!(
        image(&directory, mbid, Some(512)).unwrap().bytes,
        download.bytes
    );
    assert!(image(&directory, "../not-an-id", None).is_none());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn svg_logo_uses_only_the_commons_png_thumbnail() {
    let response = crate::json::parse(r#"{"query":{"pages":[{"title":"File:Example.svg","imageinfo":[{
        "url":"https://upload.wikimedia.org/wikipedia/commons/a/ab/Example.svg",
        "thumburl":"https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Example.svg/960px-Example.svg.png",
        "mime":"image/svg+xml","thumbmime":"image/png","size":20,
        "extmetadata":{"Artist":{"value":"Example author"},"LicenseShortName":{"value":"Public domain"},"License":{"value":"pd"},"Copyrighted":{"value":"False"}}
    }]}]}}"#).unwrap();
    let (credit, url, format, size) = media_details(&response, true).unwrap();
    assert!(url.ends_with("Example.svg.png"));
    assert_eq!((format, size), ("png", None));
    assert_eq!(credit.author, "Example author");
    assert!(details(&response).is_none());
}
