"""HTTP layer for `apex web`: a JSON API plus the static chart page.

    GET /                 the page (static/index.html)
    GET /api/symbols      the stock pool for the search box
    GET /api/chart        one stock: ?symbol=TCS&tf=1D&start=2025-01-01&end=2026-01-01
    GET /api/drawings/TCS the stock's chart drawings (data/drawings/TCS.json)
    PUT /api/drawings/TCS replace them: {"drawings": [...]}

The server only listens on 127.0.0.1, so nothing outside this Mac can
reach it.
"""

from __future__ import annotations

import logging
import threading
import webbrowser
from datetime import date
from pathlib import Path
from typing import Literal

from fastapi import FastAPI, HTTPException
from fastapi.responses import FileResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel, Field

from apex.config import Settings
from apex.web.drawings import MAX_DRAWINGS, DrawingStore
from apex.web.service import ChartService, UnknownSymbol

log = logging.getLogger(__name__)

STATIC_DIR = Path(__file__).parent / "static"


class DrawingsBody(BaseModel):
    drawings: list[dict] = Field(max_length=MAX_DRAWINGS)


def create_app(service: ChartService, drawings: DrawingStore | None = None) -> FastAPI:
    drawings = drawings or DrawingStore(service.settings.drawings_dir)
    app = FastAPI(title="ApexEngine charts", docs_url=None, redoc_url=None, openapi_url=None)
    app.mount("/static", StaticFiles(directory=STATIC_DIR), name="static")

    # Make the browser re-check the page's files on every load, so an update
    # to the page shows up without a hard refresh (a check is a cheap 304).
    @app.middleware("http")
    async def no_stale_pages(request, call_next):
        response = await call_next(request)
        response.headers["Cache-Control"] = "no-cache"
        return response

    @app.get("/", include_in_schema=False)
    def index() -> FileResponse:
        return FileResponse(STATIC_DIR / "index.html")

    # Plain `def` (not `async def`): FastAPI runs these in a worker thread,
    # so a slow data reload doesn't block the server.
    @app.get("/api/symbols")
    def symbols() -> dict:
        return service.symbols()

    @app.get("/api/chart")
    def chart(
        symbol: str,
        tf: Literal["1D", "1W", "1M"] = "1D",
        start: date | None = None,
        end: date | None = None,
    ) -> dict:
        try:
            return service.chart(symbol, tf, start, end)
        except UnknownSymbol:
            raise HTTPException(status_code=404, detail=f"{symbol.upper()} is not in the stock pool") from None

    def known(symbol: str) -> str:
        if not service.has_symbol(symbol):
            raise HTTPException(status_code=404, detail=f"{symbol.upper()} is not in the stock pool")
        return symbol.upper()

    @app.get("/api/drawings/{symbol}")
    def get_drawings(symbol: str) -> dict:
        symbol = known(symbol)
        return {"symbol": symbol, "drawings": drawings.load(symbol)}

    @app.put("/api/drawings/{symbol}")
    def put_drawings(symbol: str, body: DrawingsBody) -> dict:
        symbol = known(symbol)
        try:
            drawings.save(symbol, body.drawings)
        except ValueError as exc:
            raise HTTPException(status_code=413, detail=str(exc)) from None
        return {"symbol": symbol, "saved": len(body.drawings)}

    return app


def serve(settings: Settings, port: int = 8765, open_browser: bool = True) -> None:
    import uvicorn

    service = ChartService(settings)
    service.loaded()  # load before the first request, so the page opens fast
    url = f"http://127.0.0.1:{port}/"
    print(f"ApexEngine charts at {url}  (Ctrl+C to stop)")
    if open_browser:
        threading.Timer(1.0, webbrowser.open, args=[url]).start()
    uvicorn.run(create_app(service), host="127.0.0.1", port=port, log_level="warning")
