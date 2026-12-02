// The notes tool, with its commands read by commander.

import { Command } from "commander";
import { saveNote, allNotes } from "./notes";

const program = new Command();
program.name("notes");

program
  .command("add <text>")
  .description("Write a new note.")
  .action(saveNote);

program.command("list").action(() => {
  for (const note of allNotes()) {
    console.log(note);
  }
});

// Its name is only known when the tool runs.
const extra = process.env.NOTES_EXTRA ?? "extra";
program.command(extra).action(() => {});

program.parse();
