"""The notes tool, with its commands read by argparse."""

import argparse

from notes import handlers

PLUGINS = ["sync", "backup"]


def add_note(args):
    """Writes a new note."""
    print(args.text)


def build_parser():
    parser = argparse.ArgumentParser(prog="notes")
    commands = parser.add_subparsers(dest="command", required=True)

    add = commands.add_parser("add", help="Write a new note.")
    add.add_argument("text")
    add.set_defaults(func=add_note)

    show = commands.add_parser("show", help="Print one note.")
    show.add_argument("id")
    show.set_defaults(func=handlers.show_note)

    # The names of these come from a list at run time.
    for name in PLUGINS:
        commands.add_parser(name)
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    return args.func(args)
