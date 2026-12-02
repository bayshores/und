//! A small tool that keeps notes in a folder.

mod catalog;
mod store;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "notes")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write a new note.
    Add { text: String },
    /// Print every note.
    List,
    /// Build the list of notes again from the files.
    Reindex,
    /// Change the tags of notes.
    Tag {
        #[command(subcommand)]
        command: TagCommand,
    },
    /// Any other word runs a plugin of that name.
    #[command(external_subcommand)]
    Plugin(Vec<String>),
}

#[derive(Subcommand)]
enum TagCommand {
    /// Take a tag off every note.
    Remove { tag: String },
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Command::Add { text } => add_note(&text),
        Command::List => print_notes(),
        Command::Reindex => catalog::rebuild(),
        Command::Tag { command } => match command {
            TagCommand::Remove { tag } => {
                for mut note in store::all() {
                    note.tags.retain(|t| t != &tag);
                    store::save(&note);
                }
            }
        },
        Command::Plugin(words) => eprintln!("no plugin named {}", words[0]),
    }
}

fn add_note(text: &str) {
    store::save(&store::Note::new(text));
}

fn print_notes() {
    for note in store::all() {
        println!("{}", note.text);
    }
}
