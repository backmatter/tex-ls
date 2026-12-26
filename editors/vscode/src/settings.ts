import * as path from 'node:path';

// Documents that belong to tex-ls. Other extensions, and VS Code itself, have
// names of their own for packages, classes and documented sources.
export const languages = ['latex', 'tex', 'latex-expl3', 'doctex', 'bibtex'];

interface Configuration {
  get<T>(key: string): T | undefined;
}

// Forward only server settings. Client-only settings must never become protocol inputs.
export function serverSettings(config: Configuration) {
  return {
    lineWidth: config.get<number | null>('lineWidth') ?? undefined,
    indentWidth: config.get<number>('indentWidth'),
    texmf: {
      enabled: config.get<boolean>('texmf.enabled'),
      roots: config.get<string[]>('texmf.roots'),
      useKpsewhich: config.get<boolean>('texmf.useKpsewhich'),
      explicitOnly: config.get<boolean>('texmf.explicitOnly'),
    },
    diagnostics: { compiler: config.get<boolean>('diagnostics.compiler') },
    outline: config.get<object>('outline'),
    inlayHints: config.get<object>('inlayHints'),
    forwardSearch: {
      executable: config.get<string>('forwardSearch.executable')?.trim() || null,
      args: config.get<string[]>('forwardSearch.args'),
    },
  };
}

export function serverCommand(extensionPath: string, override: string, platform = process.platform): string {
  if (override.trim()) {
    // Preserve spaces in executable paths. No shell expansion or argument splitting.
    return override;
  }
  return path.join(extensionPath, 'server', platform === 'win32' ? 'tex-ls.exe' : 'tex-ls');
}

// What to tell somebody whose place in the PDF could not be shown.
export function forwardSearchProblem(answer: { outcome?: string; path?: string; message?: string } | null) {
  switch (answer?.outcome) {
    case 'launched': return undefined;
    case 'unconfigured': return 'Choose a PDF viewer first: set tex-ls.forwardSearch.executable and its arguments.';
    case 'missingPdf': return `There is no PDF yet at ${answer.path}. Build the document with SyncTeX data first.`;
    case 'ambiguousRoot': return 'Several documents contain this file. Name the main one with root in [build] of tex-ls.toml.';
    case 'launchFailed': return `The PDF viewer did not start. ${answer.message}`;
    default: return 'This file is not part of a document that has a PDF.';
  }
}

export async function withCurrentDocument<T>(
  document: { readonly version: number; readonly isClosed: boolean },
  token: { readonly isCancellationRequested: boolean },
  request: () => T | PromiseLike<T>,
): Promise<T | null> {
  if (document.isClosed || token.isCancellationRequested) return null;
  const version = document.version;
  const result = await request();
  return document.isClosed || document.version !== version || token.isCancellationRequested
    ? null : result;
}
