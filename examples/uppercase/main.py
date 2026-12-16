def run(command_id, attachments, query, progress):
    parts = query.split(maxsplit=1)
    return parts[1].upper() if len(parts) == 2 else ""
