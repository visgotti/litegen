"""Example: generate an image and save it."""
import os
from pathlib import Path

from litegen import LiteGenClient


def main() -> None:
    client = LiteGenClient(
        base_url=os.environ.get("LITEGEN_BASE_URL", "http://localhost:4000"),
        api_key=os.environ.get("LITEGEN_API_KEY"),
    )
    result = client.images.generate(
        prompt="a serene mountain landscape at sunset, oil painting",
        model="openai/gpt-image-2.6-flare",
        size="1024x1024",
        quality="high",
    )
    print("Image URL:", result["data"][0].get("url"))
    print("Provider:", result["provider"])
    usage = result.get("usage")
    if usage:
        print("Cost USD:", usage["cost_usd"])

    # The file itself. The key is enough, also where its link is private.
    Path("landscape.png").write_bytes(client.generations.download_asset(result["id"], 0))


if __name__ == "__main__":
    main()
