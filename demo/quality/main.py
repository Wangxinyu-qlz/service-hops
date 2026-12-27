from fastapi import FastAPI

app = FastAPI()


@app.post("/api/batch/process")
async def inspect():
    return {"ok": True}
