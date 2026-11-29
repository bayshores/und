from app.main import app


def test_scan_routes_are_registered():
    assert "/scans" in app.openapi()["paths"]
