"""The notes tool, with its commands read by click."""

import click


@click.group()
def cli():
    """Keeps notes in a folder."""


@cli.command()
@click.argument("folder")
def export_all(folder):
    """Writes every note to a folder."""
    click.echo(folder)


@cli.command("import")
@click.argument("folder")
def import_notes(folder):
    """Reads the notes of a folder."""
    click.echo(folder)
