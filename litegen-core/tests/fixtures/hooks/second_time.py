# Allows every file but the second it is asked about, for which it fails: a
# policy server that goes away for a moment while a request is under way.
asked = 0


def file_access(request, file, caller):
    global asked
    asked += 1
    if asked == 2:
        raise RuntimeError("the policy server is gone")
    return None
