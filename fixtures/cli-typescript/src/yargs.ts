// The notes tool, with its commands read by yargs.

import yargs from "yargs";
import { hideBin } from "yargs/helpers";
import { allNotes } from "./notes";

function countNotes(): void {
  console.log(allNotes().length);
}

yargs(hideBin(process.argv))
  .command("count", "Print how many notes there are.", () => {}, countNotes)
  .command(
    "show <id>",
    "Print one note.",
    (y) => y.positional("id", { type: "string" }),
    (argv) => {
      console.log(allNotes()[Number(argv.id)]);
    },
  )
  .command(`${"he"}lp-me`, "A name made at run time.", () => {}, countNotes)
  .parse();
