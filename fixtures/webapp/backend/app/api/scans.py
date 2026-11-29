"""Scan endpoints."""

from fastapi import APIRouter

router = APIRouter(prefix="/scans")
SCANS: dict[str, bytes] = {}


@router.post("")
def create_scan() -> dict[str, str]:
    scan_id = str(len(SCANS) + 1)
    SCANS[scan_id] = b""
    return {"id": scan_id}


@router.post("/{scan_id}/video")
def upload_video(scan_id: str, file: bytes) -> dict[str, str]:
    SCANS[scan_id] = file
    return {"id": scan_id}


@router.get("/{scan_id}")
def get_scan(scan_id: str) -> dict[str, int]:
    return {"size": len(SCANS[scan_id])}


@router.get("")
def list_scans(limit: int = 10) -> list[str]:
    return list(SCANS)[:limit]
