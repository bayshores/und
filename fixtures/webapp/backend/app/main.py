"""The server: answers the web app's requests."""

from fastapi import FastAPI

from .api.scans import router

app = FastAPI()
app.include_router(router)
