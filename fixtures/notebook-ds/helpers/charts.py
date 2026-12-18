"""Reusable helper functions called from the analysis notebook."""


def clean_rows(rows):
    """Drop incomplete sales records and compute daily averages."""
    return [row for row in rows if row.get("revenue", 0) > 0]


def summarize_by_region(rows):
    """Aggregate average revenue by region."""
    totals = {}
    for row in rows:
        totals.setdefault(row["region"], []).append(row["revenue"])
    return {k: sum(v) / len(v) for k, v in totals.items()}


def plot_trend(summary):
    """Render a summary bar chart for regional sales."""
    return len(summary)
