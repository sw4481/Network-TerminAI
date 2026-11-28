CREATE TABLE course_crawls (
    id TEXT PRIMARY KEY,
    course_id TEXT NOT NULL REFERENCES courses(id),
    body TEXT NOT NULL CHECK(json_valid(body))
);
CREATE TABLE course_crawl_pages (
    crawl_id TEXT NOT NULL REFERENCES course_crawls(id),
    ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 49),
    url TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('pending','running','completed','failed')),
    claim TEXT,
    source_id TEXT REFERENCES course_sources(id),
    bytes INTEGER NOT NULL DEFAULT 0 CHECK(bytes BETWEEN 0 AND 33554432),
    reservation INTEGER NOT NULL DEFAULT 0 CHECK(reservation BETWEEN 0 AND 8388608),
    error TEXT,
    PRIMARY KEY(crawl_id,ordinal),
    UNIQUE(crawl_id,url)
);
