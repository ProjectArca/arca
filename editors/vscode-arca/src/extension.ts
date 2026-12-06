import * as os from 'os';
import * as path from 'path';
import * as fs from 'fs';
import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind,
} from 'vscode-languageclient/node';

let client: LanguageClient | undefined;

function resolveArcaBinary(): string {
  const cfg = vscode.workspace.getConfiguration('arca');
  const configured = cfg.get<string>('lsp.path', 'arca').trim();
  if (configured && configured !== 'arca') {
    return configured;
  }
  const homeBin = path.join(os.homedir(), '.arca', 'bin', 'arca');
  if (fs.existsSync(homeBin)) {
    return homeBin;
  }
  return 'arca';
}

export function activate(context: vscode.ExtensionContext): void {
  const command = resolveArcaBinary();
  const serverOptions: ServerOptions = {
    run: { command, args: ['lsp'], transport: TransportKind.stdio },
    debug: { command, args: ['lsp'], transport: TransportKind.stdio },
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [{ scheme: 'file', language: 'arca' }],
    synchronize: {
      fileEvents: vscode.workspace.createFileSystemWatcher('**/*.arca'),
    },
  };

  client = new LanguageClient('arca-lsp', 'Arca Language Server', serverOptions, clientOptions);
  client.start();
  context.subscriptions.push({
    dispose: () => {
      if (client) {
        void client.stop();
      }
    },
  });
}

export function deactivate(): Thenable<void> | undefined {
  return client ? client.stop() : undefined;
}
