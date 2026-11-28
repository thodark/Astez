const vscode = require("vscode");
const { execFile } = require("child_process");

function getVylozPath() {
  return vscode.workspace.getConfiguration("astez").get("executablePath", "vyloz");
}

function runInTerminal(name, args) {
  const exe = getVylozPath();
  let terminal = vscode.window.terminals.find((t) => t.name === name);
  if (!terminal) {
    terminal = vscode.window.createTerminal(name);
  }
  terminal.show(true);
  const quoted = args.map((a) => (a.includes(" ") ? `"${a}"` : a)).join(" ");
  terminal.sendText(`${exe} ${quoted}`);
}

function activeAzFile() {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== "astez") {
    vscode.window.showWarningMessage("Open an Astez (.az) file first.");
    return null;
  }
  return editor.document;
}

function activate(context) {
  context.subscriptions.push(
    vscode.commands.registerCommand("astez.runFile", async () => {
      const doc = activeAzFile();
      if (!doc) return;
      await doc.save();
      runInTerminal("vyloz", ["run", doc.fileName]);
    }),

    vscode.commands.registerCommand("astez.testFile", async () => {
      const doc = activeAzFile();
      if (!doc) return;
      await doc.save();
      runInTerminal("vyloz", ["test", doc.fileName]);
    }),

    vscode.commands.registerCommand("astez.buildRelease", async () => {
      const doc = activeAzFile();
      if (!doc) return;
      await doc.save();
      runInTerminal("vyloz", ["build", "--release", doc.fileName]);
    }),

    vscode.commands.registerCommand("astez.formatFile", async () => {
      const doc = activeAzFile();
      if (!doc) return;
      await doc.save();
      execFile(getVylozPath(), ["fmt", doc.fileName], (err, _stdout, stderr) => {
        if (err) {
          vscode.window.showErrorMessage(`vyloz fmt failed: ${stderr || err.message}`);
        }
      });
    }),

    vscode.languages.registerDocumentFormattingEditProvider("astez", {
      provideDocumentFormattingEdits(document) {
        return new Promise((resolve) => {
          execFile(
            getVylozPath(),
            ["fmt", "--stdout", document.fileName],
            { timeout: 5000 },
            (err, stdout) => {
              if (err || !stdout) {
                resolve([]);
                return;
              }
              const fullRange = new vscode.Range(
                document.positionAt(0),
                document.positionAt(document.getText().length)
              );
              resolve([vscode.TextEdit.replace(fullRange, stdout)]);
            }
          );
        });
      },
    })
  );
}

function deactivate() {}

module.exports = { activate, deactivate };
