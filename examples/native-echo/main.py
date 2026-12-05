def echo(params, reporter):
    reporter.stream({"characters": len(params["text"])})
    return {"text": params["text"]}


METHODS = {"echo": echo}
