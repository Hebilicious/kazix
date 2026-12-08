@node-test
Feature: A release is written by hand from the pending notes
  A release is a markdown file its author writes, with the screenshots it
  shows beside it. It accounts for every pending note and consumes them, takes
  the version the notes ask of the release package, keeps no screenshot it
  does not show, says things in its own words, and holds only what an
  application can show as text and images.

  Background:
    Given a repository whose solver is at "0.1.0" and whose app is at "0.1.0"
    And the pending note "share-a-route" moves "app minor, worker minor"
    And the pending note "faster-search" moves "solver minor"

  @scenario:kazix-accepts-a-written-release @i0
  Scenario: A release that consumes every pending note at the version they ask is accepted with the files it regenerates
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.

      ## Share a route

      Publish it from the result page and anyone with the link sees it.

      ![The shared route page](./share.png)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    And the branch changes "build/inputs.yml"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-release-at-another-version @i0
  Scenario: A release named for a version the notes do not ask is refused
    Given the branch adds the release "0.1.1":
      """
      ---
      version: 0.1.1
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.

      ## Share a route

      Publish it from the result page and anyone with the link sees it.

      ![The shared route page](./share.png)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the release "0.1.1" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.1.1"
    When the branch is checked
    Then the check refuses it, naming "0.1.1"

  @scenario:kazix-refuses-a-release-that-misses-a-note @i0
  Scenario: A release that leaves out a pending note is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.

      ## Share a route

      Publish it from the result page and anyone with the link sees it.

      ![The shared route page](./share.png)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "faster-search"

  @scenario:kazix-refuses-a-missing-screenshot @i0
  Scenario: A release that shows a screenshot it does not carry is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.

      ## Share a route

      Publish it from the result page and anyone with the link sees it.

      ![The shared route page](./share.png)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "share.png"

  @scenario:kazix-refuses-a-clip-without-its-fallback @i0
  Scenario: A release that shows a WebM clip without the MP4 beside it is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.

      ![Sharing a route from its result page](./share.webm)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the release "0.2.0" has the screenshot "share.webm"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "share.mp4"

  @scenario:kazix-refuses-an-unshown-screenshot @i3
  Scenario: A release that carries a screenshot it never shows is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.

      ## Share a route

      Publish it from the result page and anyone with the link sees it.

      ![The shared route page](./share.png)

      ### Fixes

      - **Map** trade tooltips no longer cover the route
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    And the release "0.2.0" has the screenshot "unused.png"
    When the branch is checked
    Then the check refuses it, naming "unused.png"

  @scenario:kazix-accepts-a-corrected-release @i0
  Scenario: A branch that corrects the words of a merged release is accepted without a note of its own
    Given the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch changes the release "0.2.0" to read:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to everyone
      notes: [share-a-route]
      ---

      A route you solved is now a link everyone can open.
      """
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-correction-that-changes-the-consumed-notes @i0
  Scenario: A correction that changes the notes a merged release consumed is refused
    Given the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch changes the release "0.2.0" to read:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.
      """
    When the branch is checked
    Then the check refuses it, naming "share-a-route"

  @scenario:kazix-refuses-a-removed-release @i0
  Scenario: A branch that removes a merged release is refused
    Given the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch removes the release "0.2.0"
    When the branch is checked
    Then the check refuses it, naming ".kazix/releases/0.2.0/release.md"

  @scenario:kazix-accepts-a-corrected-release-screenshot @i0
  Scenario: A branch that replaces a merged release's screenshot is accepted
    Given the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.

      ![The shared route page](./share.png)
      """
    And the published release "0.2.0" carries the screenshot "share.png"
    And the branch replaces the screenshot "share.png" of the release "0.2.0"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-correction-that-strands-a-screenshot @i0
  Scenario: A correction that stops showing a screenshot it still carries is refused
    Given the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.

      ![The shared route page](./share.png)
      """
    And the published release "0.2.0" carries the screenshot "share.png"
    And the branch changes the release "0.2.0" to read:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    When the branch is checked
    Then the check refuses it, naming "share.png lies beside it but the release never shows it"

  @scenario:kazix-refuses-a-pasted-release @i0
  Scenario: A release that pastes a note is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A solved route is published from its result page as a link anyone can open.

      ![The shared route page](./share.png)
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "share-a-route"

  @scenario:kazix-reads-release-blocks @i3
  Scenario: A release reads as the blocks an application shows, its marks as written
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      ## Share a route

      Open the **result page** and press *Share*.

      ![The shared route page](./share.png)

      ![Sharing a route from its result page](./share.webm)

      ### Fixes

      - **Map** Trade tooltips no longer cover the route
      """
    Then the release "0.2.0" reads as blocks:
      """
      [
        { "kind": "heading", "level": 2, "spans": [{ "text": "Share a route" }] },
        {
          "kind": "paragraph",
          "spans": [
            { "text": "Open the " },
            { "text": "result page", "strong": true },
            { "text": " and press " },
            { "text": "Share", "emphasis": true },
            { "text": "." }
          ]
        },
        { "kind": "image", "src": "share.png", "alt": "The shared route page" },
        { "kind": "video", "src": "share.webm", "fallback": "share.mp4", "alt": "Sharing a route from its result page" },
        { "kind": "heading", "level": 3, "spans": [{ "text": "Fixes" }] },
        {
          "kind": "list",
          "ordered": false,
          "items": [[{ "text": "Map", "strong": true }, { "text": " Trade tooltips no longer cover the route" }]]
        }
      ]
      """

  @scenario:kazix-reads-a-film @i3 @new-behaviour
  Scenario: A poster that links to an MP4 on another host reads as a film the application streams
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      Watch the launch film.

      [![The launch film, opening on a ship at night](./film.webp)](https://media.example.test/launch.mp4)
      """
    Then the release "0.2.0" reads as blocks:
      """
      [
        { "kind": "paragraph", "spans": [{ "text": "Watch the launch film." }] },
        {
          "kind": "film",
          "stream": "https://media.example.test/launch.mp4",
          "poster": "film.webp",
          "alt": "The launch film, opening on a ship at night"
        }
      ]
      """

  @scenario:kazix-orders-releases-by-version @i2
  Scenario: Releases reach the application newest first, by semantic version
    Given releases "0.9.0, 0.10.0, 0.2.0" were written on "2026-10-07"
    Then the application lists them as "0.10.0, 0.9.0, 0.2.0"

  @scenario:kazix-renders-the-github-body @i3
  Scenario: The GitHub release carries the same markdown with its screenshots uploaded and its clips and films linked
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      Publish a route and share the link.

      ![The shared route page](./share.png)

      ![Sharing a route from its result page](./share.webm)

      [![The launch film](./film.webp)](https://media.example.test/launch.mp4)
      """
    When the release "0.2.0" goes to GitHub
    Then its GitHub body reads:
      """
      Publish a route and share the link.

      ![The shared route page](https://example.test/releases/download/v0.2.0/share.png)

      [▶ Sharing a route from its result page](https://example.test/releases/download/v0.2.0/share.mp4)

      [![The launch film](https://example.test/releases/download/v0.2.0/film.webp)](https://media.example.test/launch.mp4)
      """

  @i0
  Scenario Outline: A release holding what an application cannot show is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      <markdown>
      """
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "<subject>"

    @scenario:kazix-refuses-release-markdown/top-heading
    Examples: Top heading
      | markdown | subject |
      | # Share a route | h1 |

    @scenario:kazix-refuses-release-markdown/html
    Examples: Html
      | markdown | subject |
      | Read <a href='https://example.test'>the guide</a>. | <a href |

    @scenario:kazix-refuses-release-markdown/relative-link
    Examples: Relative link
      | markdown | subject |
      | Read [the guide](/guide). | /guide |

    @scenario:kazix-refuses-release-markdown/nested-list
    Examples: Nested list
      | markdown | subject |
      | - Routes\n  - Shared | list inside a list |

    @scenario:kazix-refuses-release-markdown/inline-screenshot
    Examples: Inline screenshot
      | markdown | subject |
      | See ![the page](./share.png) here. | ./share.png |

    @scenario:kazix-refuses-release-markdown/linked-screenshot
    Examples: Linked screenshot
      | markdown | subject |
      | [![The page](./share.png)](https://example.test/) | a screenshot that links somewhere is a film's poster |

    @scenario:kazix-refuses-release-markdown/film-poster-of-another-kind
    Examples: Film poster of another kind
      | markdown | subject |
      | [![The launch film](./film.gif)](https://media.example.test/launch.mp4) | is not a png, jpg or webp beside release.md |

    @scenario:kazix-refuses-release-markdown/film-without-alt-text
    Examples: Film without alt text
      | markdown | subject |
      | [![](./film.webp)](https://media.example.test/launch.mp4) | has no alt text |

    @scenario:kazix-refuses-release-markdown/code-block
    Examples: Code block
      | markdown | subject |
      | ```\nmoon run kazix:release\n``` | is not something a release shows |

    @scenario:kazix-refuses-release-markdown/reference-screenshot
    Examples: Reference screenshot
      | markdown | subject |
      | ![The page][page]\n\n[page]: ./share.png | a reference-style link or screenshot |

    @scenario:kazix-refuses-release-markdown/code-in-list
    Examples: Code in list
      | markdown | subject |
      | - Run this:\n\n  ```\n  moon run kazix:release\n  ``` | inside a list item |

    @scenario:kazix-refuses-release-markdown/two-paragraph-item
    Examples: Two paragraph item
      | markdown | subject |
      | - First line\n\n  Second paragraph | a list item of several paragraphs |

    @scenario:kazix-refuses-release-markdown/item-without-area
    Examples: Item without an area
      | markdown | subject |
      | - Trade tooltips no longer cover the route | opens with its area in bold |

    @scenario:kazix-refuses-release-markdown/unknown-area
    Examples: Unknown area
      | markdown | subject |
      | - **Harbour** Trade tooltips no longer cover the route | opens with its area in bold |

  @i4
  Scenario Outline: A screenshot or clip keeps the size its file records, so the application reserves its space
    Then the file "<file>" reads as <width> by <height>

    @scenario:kazix-reads-media-size/png
    Examples: PNG
      | file           | width | height |
      | screenshot.png | 48    | 30     |

    @scenario:kazix-reads-media-size/jpeg
    Examples: JPEG
      | file           | width | height |
      | screenshot.jpg | 64    | 36     |

    @scenario:kazix-reads-media-size/lossy-webp
    Examples: Lossy WebP
      | file       | width | height |
      | lossy.webp | 90    | 50     |

    @scenario:kazix-reads-media-size/lossless-webp
    Examples: Lossless WebP
      | file          | width | height |
      | lossless.webp | 30    | 20     |

    @scenario:kazix-reads-media-size/extended-webp
    Examples: Extended WebP
      | file          | width | height |
      | extended.webp | 70    | 40     |

    @scenario:kazix-reads-media-size/mp4
    Examples: MP4
      | file     | width | height |
      | clip.mp4 | 80    | 50     |

  @scenario:kazix-accepts-a-release-in-each-language @i0
  Scenario: A release written in each language the repository writes in, block for block, is accepted
    Given the repository writes its releases in "fr" too, from "0.2.0"
    And the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a [link](https://example.test/share) anyone can open.

      ![The shared route page](./share.png)

      - **Map** trade tooltips no longer cover the route
      """
    And the branch adds the "fr" version of the release "0.2.0":
      """
      ---
      version: 0.2.0
      title: Envoyez votre route à qui vous voulez
      source: 1e386daea624
      ---

      Une route résolue devient un [lien](https://example.test/share) que tout le monde peut ouvrir.

      ![La page d'une route partagée](./share.png)

      - **Carte** les infobulles de commerce ne couvrent plus la route
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the branch is accepted

  @scenario:kazix-refuses-a-release-missing-a-language @i0
  Scenario: A release without the version of a language the repository writes in is refused
    Given the repository writes its releases in "fr" too, from "0.2.0"
    And the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "release.fr.md is missing"

  @scenario:kazix-accepts-a-release-before-a-language-starts @i3
  Scenario: A release older than the version a language starts at needs no version in it
    Given the repository writes its releases in "fr" too, from "0.3.0"
    And the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the branch is accepted

  @i0
  Scenario Outline: A language's version out of step with the release it translates is refused
    Given the repository writes its releases in "fr" too, from "0.2.0"
    And the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a [link](https://example.test/share) anyone can open.

      ![The shared route page](./share.png)

      - **Map** trade tooltips no longer cover the route
      """
    And the branch adds the "fr" version of the release "0.2.0":
      """
      ---
      version: 0.2.0
      title: Envoyez votre route à qui vous voulez
      source: 1e386daea624
      ---

      <markdown>
      """
    And the release "0.2.0" has the screenshot "share.png"
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "<subject>"

    @scenario:kazix-refuses-a-translation-out-of-step/missing-block
    Examples: A block left out
      | markdown | subject |
      | Une route résolue devient un [lien](https://example.test/share) que tout le monde peut ouvrir.\n\n- **Carte** les infobulles ne couvrent plus la route | holds 2 blocks where release.md holds 3 |

    @scenario:kazix-refuses-a-translation-out-of-step/extra-item
    Examples: An extra list item
      | markdown | subject |
      | Une route résolue devient un [lien](https://example.test/share) que tout le monde peut ouvrir.\n\n![La page d'une route partagée](./share.png)\n\n- **Carte** les infobulles ne couvrent plus la route\n- **Carte** les routes sont plus courtes | a list of 2 items |

    @scenario:kazix-refuses-a-translation-out-of-step/other-screenshot
    Examples: Another screenshot
      | markdown | subject |
      | Une route résolue devient un [lien](https://example.test/share) que tout le monde peut ouvrir.\n\n![La page d'une route partagée](./partage.png)\n\n- **Carte** les infobulles ne couvrent plus la route | the screenshot partage.png |

    @scenario:kazix-refuses-a-translation-out-of-step/other-link
    Examples: Another link
      | markdown | subject |
      | Une route résolue devient un [lien](https://example.test/fr) que tout le monde peut ouvrir.\n\n![La page d'une route partagée](./share.png)\n\n- **Carte** les infobulles ne couvrent plus la route | https://example.test/fr |

    @scenario:kazix-refuses-a-translation-out-of-step/item-without-area
    Examples: An item without its area
      | markdown | subject |
      | Une route résolue devient un [lien](https://example.test/share) que tout le monde peut ouvrir.\n\n![La page d'une route partagée](./share.png)\n\n- les infobulles ne couvrent plus la route | block 3 |

  @scenario:kazix-refuses-a-correction-that-leaves-a-language-behind @i0
  Scenario: A correction that adds to a release without its language's version is refused
    Given the repository writes its releases in "fr" too, from "0.2.0"
    And the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    And the "fr" version of the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      title: Envoyez votre route à qui vous voulez
      source: 559d5fcb328f
      ---

      Une route résolue devient un lien que tout le monde peut ouvrir.
      """
    And the branch changes the release "0.2.0" to read:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.

      Anyone with the link sees it without signing in.
      """
    When the branch is checked
    Then the check refuses it, naming "release.fr.md: holds 1 blocks where release.md holds 2"

  @scenario:kazix-refuses-a-correction-that-rewords-past-a-language @i0
  Scenario: A correction that rewords a release, keeping its shape, without its language's version is refused
    Given the repository writes its releases in "fr" too, from "0.2.0"
    And the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solved is now a link anyone can open.
      """
    And the "fr" version of the release "0.2.0" was published reading:
      """
      ---
      version: 0.2.0
      title: Envoyez votre route à qui vous voulez
      source: 559d5fcb328f
      ---

      Une route résolue devient un lien que tout le monde peut ouvrir.
      """
    And the branch changes the release "0.2.0" to read:
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route]
      ---

      A route you solve becomes a link anyone can open.
      """
    When the branch is checked
    Then the check refuses it, naming "release.fr.md translates an earlier English text (source: 559d5fcb328f); translate the current release.md again and set source: 741ce8d14d1b"

  @scenario:kazix-refuses-an-unlisted-language @i3
  Scenario: A version in a language the repository does not write in is refused
    Given the branch adds the release "0.2.0":
      """
      ---
      version: 0.2.0
      date: 2026-10-07
      title: Send your route to anyone
      notes: [share-a-route, faster-search]
      ---

      A route you solved is now a link anyone can open.
      """
    And the branch adds the "de" version of the release "0.2.0":
      """
      ---
      version: 0.2.0
      title: Teile deine Route
      source: 559d5fcb328f
      ---

      Eine gelöste Route ist jetzt ein Link, den jeder öffnen kann.
      """
    And the branch removes the pending note "share-a-route"
    And the branch removes the pending note "faster-search"
    And the branch raises the app to "0.2.0"
    When the branch is checked
    Then the check refuses it, naming "de is not a language release.languages in kazix.json lists"
