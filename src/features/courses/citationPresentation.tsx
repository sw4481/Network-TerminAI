import ReactMarkdown from 'react-markdown';
import { safeCourseLink } from './api';
import type { Citation, CourseDetail, LessonView, Locator, SourceRecord } from './types';

export const reviewBoilerplate = new Set([
  'Automated structural checks do not establish factual support for every claim; human review is required.',
  'Generated, not factually verified. Inspect the source cautions, worked demonstration and original evidence before accepting this lesson. Other lessons may continue independently.',
  'Native compiler output is an unverified draft. Review every substantive claim against the retained source; source-reference ambiguity is unresolved unless explicitly reviewed.',
  'A source navigation excerpt was generated directly from retained text. These excerpts locate approved sources; factual support is checked against the full source evidence, not inferred from the excerpt.',
  'Accepted by a local operator after source comparison; this is not automated factual certification.',
]);
export type PresentedCitation = { id: string; number: number; source: SourceRecord | undefined; ordinal: number; quotes: string[] };
export function lessonCitations(lesson: LessonView['lesson'], detail: CourseDetail): PresentedCitation[] {
  const groups = new Map<string, PresentedCitation>();
  const citations: Citation[] = [...lesson.citations, ...lesson.worked_examples.flatMap(example => example.citations), ...lesson.diagrams.flatMap(diagram => diagram.citations)];
  for (const citation of citations) {
    let group = groups.get(citation.evidence_id);
    if (!group) {
      const boundary = citation.evidence_id.lastIndexOf(':');
      const suffix = citation.evidence_id.slice(boundary + 1);
      const ordinal = Number(suffix);
      const source = boundary > 0 && /^\d+$/.test(suffix) && Number.isSafeInteger(ordinal) ? detail.sources.find(source => source.id === citation.evidence_id.slice(0, boundary)) : undefined;
      group = { id: citation.evidence_id, number: groups.size + 1, source, ordinal, quotes: [] };
      groups.set(group.id, group);
    }
    if (citation.quote !== null && !group.quotes.includes(citation.quote)) group.quotes.push(citation.quote);
  }
  return [...groups.values()];
}
export const citationTitle = (citation: PresentedCitation) => citation.source ? `Source ${citation.number} / ${citation.source.metadata.title}` : 'Unresolved source';
export function citationLocator(locator: Locator): string {
  const time = (ms: number) => `${Math.floor(ms / 60000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, '0')}${ms % 1000 ? `.${String(ms % 1000).padStart(3, '0')}` : ''}`;
  switch (locator.kind) {
    case 'pdf': return `Page ${locator.page}`;
    case 'pdf_pages': return `${locator.pages.length === 1 ? 'Page' : 'Pages'} ${locator.pages.join(', ')}`;
    case 'lines': return locator.start === locator.end ? `Line ${locator.start}` : `Lines ${locator.start}–${locator.end}`;
    case 'html':
    case 'document': return `Block ${locator.block}${locator.heading ? ` · ${locator.heading}` : ''}`;
    case 'slide': return `Slide ${locator.slide}`;
    case 'sheet': return `Sheet ${locator.index}${locator.name ? ` · ${locator.name}` : ''}`;
    case 'time': return `${time(locator.start_ms)}–${time(locator.end_ms)}`;
  }
}

type TextNode = { type: string; value?: string; children?: TextNode[]; url?: string; position?: { start: { offset?: number }; end: { offset?: number } }; data?: { hProperties: Record<string, string> } };
// Use original Markdown offsets so formatting inside a quotation stays verbatim.
function references({ text }: { text: string }) {
  const quotations = [...text.matchAll(/"[^"\n]*"|“[^”\n]*”|‘[^’\n]*’|(?<!\w)'[^'\n]*'(?!\w)/g)].map(match => [match.index!, match.index! + match[0].length]);
  return (tree: TextNode) => {
    const walk = (node: TextNode) => {
      if (['code', 'inlineCode', 'blockquote', 'link', 'linkReference', 'image', 'imageReference', 'html'].includes(node.type) || !node.children) return;
      node.children = node.children.flatMap(child => {
        if (child.type !== 'text' || !child.value) { walk(child); return [child]; }
        const offset = child.position?.start.offset, stop = child.position?.end.offset;
        // Escapes/entities change offsets; leave those nodes untouched rather than guessing.
        if (offset === undefined || stop === undefined || text.slice(offset, stop) !== child.value) return [child];
        const result: TextNode[] = [];
        let end = 0;
        for (const match of child.value.matchAll(/\[([^\[\]\s]+:\d+)\]/g)) {
          if (quotations.some(([start, stop]) => offset + match.index! >= start && offset + match.index! < stop)) continue;
          result.push({ type: 'text', value: child.value.slice(end, match.index) });
          result.push({ type: 'link', url: '#course-source', data: { hProperties: { 'data-course-evidence': match[1] } }, children: [{ type: 'text', value: match[0] }] });
          end = match.index! + match[0].length;
        }
        return [...result, { type: 'text', value: child.value.slice(end) }];
      });
    };
    walk(tree);
  };
}
export function CitationMarkdown({ text, citations, inspect }: { text: string; citations: PresentedCitation[]; inspect: (citation: PresentedCitation) => void }) {
  return <ReactMarkdown skipHtml disallowedElements={['img', 'iframe', 'video', 'audio']} remarkPlugins={[[references, { text }]]} components={{ a: ({ href, children, node }) => {
    const id = node?.properties?.['data-course-evidence'];
    if (href === '#course-source' && typeof id === 'string') {
      const citation = citations.find(citation => citation.id === id && citation.source);
      return citation ? <button className="courses-source-reference" title="Retained source navigation, not claim verification" aria-label={citationTitle(citation)} onClick={() => inspect(citation)}>Source {citation.number}</button> : <span className="courses-unresolved-source" title={id}>Unresolved source</span>;
    }
    const safe = safeCourseLink(href);
    return safe ? <a href={safe} target="_blank" rel="noopener noreferrer">{children}</a> : <span>{children}</span>;
  } }}>{text}</ReactMarkdown>;
}
