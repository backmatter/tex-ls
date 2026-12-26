import * as vscode from 'vscode';
import { LanguageClient, type LanguageClientOptions } from 'vscode-languageclient/node';
import { semanticHighlighting, suggestArguments } from './features';
import { forwardSearchProblem, languages, serverCommand, serverSettings, withCurrentDocument } from './settings';

let controller: Controller | undefined;

function settings(uri?: vscode.Uri) {
  return serverSettings(vscode.workspace.getConfiguration('tex-ls', uri));
}

class Controller {
  private client: LanguageClient | undefined;
  private pending: Promise<void> = Promise.resolve();
  private disposed = false;

  constructor(private readonly context: vscode.ExtensionContext, private readonly output: vscode.LogOutputChannel) {}

  // Serialize restarts, configuration changes, and shutdown so only one server runs.
  schedule(action: () => Promise<void>): Promise<void> {
    this.pending = this.pending.then(async () => {
      if (!this.disposed) await action();
    }).catch((error: unknown) => {
      this.output.appendLine(String(error));
      void vscode.window.showErrorMessage(
        'tex-ls could not start or update the language server. Check tex-ls.server.path or reinstall the extension.',
        'Show Output',
      ).then((choice) => { if (choice) this.output.show(); });
    });
    return this.pending;
  }

  async restart(): Promise<void> {
    const previous = this.client;
    this.client = undefined;
    await previous?.dispose();
    const command = serverCommand(this.context.extensionPath,
      vscode.workspace.getConfiguration('tex-ls').get<string>('server.path', ''));
    const options: LanguageClientOptions = {
      documentSelector: languages.flatMap((language) =>
        ['file', 'untitled'].map((scheme) => ({ language, scheme }))),
      initializationOptions: settings(),
      outputChannel: this.output,
      traceOutputChannel: this.output,
      middleware: {
        workspace: {
          configuration: async (params, token, next) => {
            const values = await next(params, token);
            if (!Array.isArray(values)) return values;
            return params.items.map((item, index) => item.section === 'tex-ls'
              ? settings(item.scopeUri ? vscode.Uri.parse(item.scopeUri) : undefined)
              : values[index]);
          },
        },
        provideDocumentFormattingEdits: (document, options, token, next) =>
          withCurrentDocument(document, token, () => next(document, options, token)),
        provideDocumentRangeFormattingEdits: (document, range, options, token, next) =>
          withCurrentDocument(document, token, () => next(document, range, options, token)),
        provideDocumentRangesFormattingEdits: (document, ranges, options, token, next) =>
          withCurrentDocument(document, token, () => next(document, ranges, options, token)),
        provideOnTypeFormattingEdits: (document, position, character, options, token, next) =>
          withCurrentDocument(document, token, () => next(document, position, character, options, token)),
      },
    };
    this.output.appendLine(`Starting ${command} lsp`);
    const client = new LanguageClient('tex-ls', 'tex-ls', { command, args: ['lsp'] }, options);
    client.registerFeatures([semanticHighlighting, suggestArguments]);
    this.client = client;
    try {
      await client.start();
    } catch (error) {
      this.client = undefined;
      await client.dispose();
      throw error;
    }
  }

  async configure(): Promise<void> {
    if (this.client?.isRunning()) {
      await this.client.sendNotification('workspace/didChangeConfiguration', { settings: settings() });
    }
  }

  async execute<T>(command: string, argument: object): Promise<T> {
    await this.pending;
    if (!this.client?.isRunning()) {
      throw new Error('tex-ls is not running. Use tex-ls: Restart Language Server.');
    }
    return this.client.sendRequest('workspace/executeCommand', { command, arguments: [argument] });
  }

  async dispose(): Promise<void> {
    this.disposed = true;
    await this.pending;
    await this.client?.dispose();
    this.client = undefined;
  }
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  if (!vscode.workspace.isTrusted) return;
  const output = vscode.window.createOutputChannel('tex-ls', { log: true });
  const server = new Controller(context, output);
  controller = server;
  const register = (name: string, action: () => unknown) => context.subscriptions.push(
    vscode.commands.registerCommand(name, async () => {
      try { return await action(); }
      catch (error) { void vscode.window.showErrorMessage(String(error)); return undefined; }
    }),
  );
  register('tex-ls.restartServer', () => server.schedule(() => server.restart()));
  register('tex-ls.showOutput', () => output.show());
  const sourceDocument = () => {
    const document = vscode.window.activeTextEditor?.document;
    if (!document || !languages.includes(document.languageId)
      || !['file', 'untitled'].includes(document.uri.scheme)) {
      throw new Error('Open a LaTeX or BibTeX document first.');
    }
    return document;
  };
  register('tex-ls.fixAll', async () => {
    const document = sourceDocument();
    const version = document.version;
    const actions = await vscode.commands.executeCommand<(vscode.CodeAction | vscode.Command)[]>(
      'vscode.executeCodeActionProvider', document.uri,
      new vscode.Range(0, 0, 0, 0), 'source.fixAll.tex-ls',
    );
    // The edit is for this text, whatever has the focus by now.
    if (document.isClosed || document.version !== version) return false;
    const fix = actions?.find((action): action is vscode.CodeAction =>
      'edit' in action && action.kind?.value === 'source.fixAll.tex-ls' && !!action.edit);
    if (!fix?.edit) return false;
    return vscode.workspace.applyEdit(fix.edit);
  });

  register('tex-ls.showInPdf', async () => {
    const source = sourceDocument();
    const { line, character } = vscode.window.activeTextEditor!.selection.active;
    const answer = await server.execute<{ outcome: string; path?: string; message?: string } | null>(
      'tex-ls.forwardSearch', { uri: source.uri.toString(), position: { line, character } });
    const problem = forwardSearchProblem(answer);
    if (!problem) return true;
    const about = answer?.outcome === 'unconfigured' ? ['Open Settings'] : [];
    void vscode.window.showWarningMessage(problem, ...about).then((choice) => {
      if (choice) void vscode.commands.executeCommand('workbench.action.openSettings', 'tex-ls.forwardSearch');
    });
    return false;
  });

  // Keep one read-only report per window. Inspection never writes project files.
  const reportUri = vscode.Uri.parse('tex-ls-project:/project.json');
  const reportChanged = new vscode.EventEmitter<vscode.Uri>();
  let report = '';
  context.subscriptions.push(reportChanged,
    vscode.workspace.registerTextDocumentContentProvider('tex-ls-project', {
      onDidChange: reportChanged.event,
      provideTextDocumentContent: () => report,
    }));
  register('tex-ls.showProject', async () => {
    const source = sourceDocument();
    if (source.uri.scheme !== 'file') {
      throw new Error('Save this document before inspecting its project.');
    }
    const result = await server.execute('tex-ls.inspectProject', { uri: source.uri.toString() });
    report = JSON.stringify(result, null, 2) + '\n';
    reportChanged.fire(reportUri);
    const document = await vscode.workspace.openTextDocument(reportUri);
    await vscode.window.showTextDocument(document, { viewColumn: vscode.ViewColumn.Beside, preview: true });
  });
  context.subscriptions.push(output, vscode.workspace.onDidChangeConfiguration((event) => {
    if (!event.affectsConfiguration('tex-ls')) return;
    const restart = ['tex-ls.server.path', 'tex-ls.texmf']
      .some((key) => event.affectsConfiguration(key));
    void server.schedule(() => restart ? server.restart() : server.configure());
  }));
  await server.schedule(() => server.restart());
}

export async function deactivate(): Promise<void> {
  await controller?.dispose();
  controller = undefined;
}
