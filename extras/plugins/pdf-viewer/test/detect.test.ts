import { test } from "node:test";
import assert from "node:assert/strict";

import {
  OptOuts,
  canProbe,
  classify,
  documentKey,
  fileNameOf,
  fileUrlOf,
  hostOf,
  isPdfMime,
  isPluginPage,
  localPathOf,
  looksLikePdfUrl,
  pageFragment,
  sameDocument,
  stripUrl,
} from "../src/detect.ts";

test("PDF addresses are recognized with queries and fragments stripped", () => {
  assert.equal(looksLikePdfUrl("https://example.com/paper.pdf"), true);
  assert.equal(looksLikePdfUrl("https://example.com/PAPER.PDF?download=1#page=3"), true);
  assert.equal(looksLikePdfUrl("http://example.com/files/report.pdf/"), true);
  assert.equal(looksLikePdfUrl("file:///Users/me/Documents/a%20b.pdf"), true);
  assert.equal(looksLikePdfUrl("file:///C:/Users/me/a.pdf"), true);
  assert.equal(looksLikePdfUrl("https://example.com/pdf"), false);
  assert.equal(looksLikePdfUrl("https://example.com/page.html?file=a.pdf"), false);
  assert.equal(looksLikePdfUrl("https://example.com/#a.pdf"), false);
  assert.equal(looksLikePdfUrl("ftp://example.com/a.pdf"), false);
  assert.equal(looksLikePdfUrl("data:application/pdf;base64,AAAA"), false);
  assert.equal(looksLikePdfUrl(""), false);
  assert.equal(looksLikePdfUrl(null), false);
});

test("arXiv and OpenReview PDF routes without an extension count as PDFs", () => {
  assert.equal(looksLikePdfUrl("https://arxiv.org/pdf/2401.01234"), true);
  assert.equal(looksLikePdfUrl("https://arxiv.org/pdf/2401.01234v2"), true);
  assert.equal(looksLikePdfUrl("https://export.arxiv.org/pdf/hep-th/9901001"), true);
  assert.equal(looksLikePdfUrl("https://arxiv.org/abs/2401.01234"), false);
  assert.equal(looksLikePdfUrl("https://notarxiv.org/pdf/2401.01234"), false);
  assert.equal(looksLikePdfUrl("https://openreview.net/pdf?id=abc123"), true);
  assert.equal(looksLikePdfUrl("https://openreview.net/forum?id=abc123"), false);
});

test("content types are matched on their essence", () => {
  assert.equal(isPdfMime("application/pdf"), true);
  assert.equal(isPdfMime("Application/PDF; charset=binary"), true);
  assert.equal(isPdfMime("application/x-pdf"), true);
  assert.equal(isPdfMime("text/html"), false);
  assert.equal(isPdfMime(""), false);
  assert.equal(isPdfMime(null), false);
});

test("only web addresses that could be a PDF are probed", () => {
  assert.equal(canProbe("https://example.com/download?id=7"), true);
  assert.equal(canProbe("https://example.com/index.html"), false);
  assert.equal(canProbe("https://example.com/logo.png"), false);
  assert.equal(canProbe("file:///tmp/a"), false);
  assert.equal(canProbe("ardia://settings"), false);
});

test("addresses split into host, path, name and local path", () => {
  assert.equal(stripUrl("https://a.test/x.pdf?y=1#page=2"), "https://a.test/x.pdf");
  assert.equal(hostOf("https://user@Docs.Example.com:8443/a.pdf"), "docs.example.com");
  assert.equal(fileNameOf("https://a.test/papers/attention%20is%20all.pdf?x"), "attention is all.pdf");
  assert.equal(fileNameOf("https://arxiv.org/pdf/2401.01234"), "2401.01234.pdf");
  assert.equal(fileNameOf("https://a.test/"), "Document.pdf");
  assert.equal(localPathOf("file:///Users/me/My%20Files/a.pdf#page=2"), "/Users/me/My Files/a.pdf");
  assert.equal(localPathOf("file:///C:/Users/me/a.pdf"), "C:/Users/me/a.pdf");
  assert.equal(localPathOf("https://a.test/a.pdf"), null);
});

test("local paths become file addresses that round-trip", () => {
  assert.equal(fileUrlOf("/Users/me/My Files/a#1.pdf"), "file:///Users/me/My%20Files/a%231.pdf");
  assert.equal(fileUrlOf("C:\\Users\\me\\a b.pdf"), "file:///C:/Users/me/a%20b.pdf");
  assert.equal(localPathOf(fileUrlOf("/tmp/x y/z.pdf")), "/tmp/x y/z.pdf");
});

test("the page fragment opens at that page", () => {
  assert.equal(pageFragment("https://a.test/a.pdf#page=4"), 3);
  assert.equal(pageFragment("https://a.test/a.pdf#zoom=50&page=12"), 11);
  assert.equal(pageFragment("https://a.test/a.pdf#page=0"), null);
  assert.equal(pageFragment("https://a.test/a.pdf"), null);
});

test("classification sends PDFs to the viewer, probes the unknown and skips the rest", () => {
  const optOuts = new OptOuts();
  assert.equal(classify({ id: "1", url: "https://a.test/a.pdf" }, optOuts), "pdf");
  assert.equal(classify({ id: "1", url: "https://a.test/download?id=1" }, optOuts), "maybe");
  assert.equal(classify({ id: "1", url: "https://a.test/index.html" }, optOuts), "no");
  assert.equal(classify({ id: "1", url: "ardia://plugin/pdf-viewer/open" }, optOuts), "no");
  assert.equal(classify({ id: "1", url: "" }, optOuts), "no");
  assert.equal(isPluginPage("ardia://plugin/pdf-viewer/open/"), true);
});

test("switching a tab to the original viewer holds only for that document", () => {
  const optOuts = new OptOuts();
  optOuts.set("1", "https://a.test/a.pdf#page=2");
  assert.equal(classify({ id: "1", url: "https://a.test/a.pdf" }, optOuts), "no");
  assert.equal(classify({ id: "2", url: "https://a.test/a.pdf" }, optOuts), "pdf");
  optOuts.forgetIfMoved("1", "https://a.test/a.pdf#page=9");
  assert.equal(optOuts.holds("1"), true);
  optOuts.forgetIfMoved("1", "https://a.test/a.pdf?again");
  assert.equal(optOuts.holds("1"), false, "a different query is a different document");
  optOuts.set("1", "https://a.test/a.pdf");
  optOuts.forgetIfMoved("1", "https://a.test/b.pdf");
  assert.equal(optOuts.holds("1"), false);
  assert.equal(classify({ id: "1", url: "https://a.test/a.pdf" }, optOuts), "pdf");
  optOuts.set("3", "https://a.test/c.pdf");
  optOuts.clear("3");
  assert.equal(optOuts.size(), 0);
  assert.equal(sameDocument("https://a.test/a.pdf#page=1", "https://a.test/a.pdf"), true);
  assert.equal(sameDocument(null, "https://a.test/a.pdf"), false);
});

test("a document is its address without the fragment, query included", () => {
  assert.equal(documentKey("https://openreview.net/pdf?id=A#page=3"), "https://openreview.net/pdf?id=A");
  assert.equal(documentKey(" https://a.test/a.pdf "), "https://a.test/a.pdf");
  assert.equal(sameDocument("https://openreview.net/pdf?id=A", "https://openreview.net/pdf?id=B"), false);
  assert.equal(sameDocument("https://openreview.net/pdf?id=A#page=2", "https://openreview.net/pdf?id=A"), true);
  assert.equal(pageFragment("https://openreview.net/pdf?id=A#page=5"), 4);
  assert.equal(pageFragment("https://openreview.net/pdf?page=5"), null);
  const optOuts = new OptOuts();
  optOuts.set("1", "https://openreview.net/pdf?id=A");
  assert.equal(classify({ id: "1", url: "https://openreview.net/pdf?id=A#page=2" }, optOuts), "no");
  assert.equal(classify({ id: "1", url: "https://openreview.net/pdf?id=B" }, optOuts), "pdf");
});
