<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The search engines and their privacy levels

Issue #2666. The list that Settings, Search offers, how each engine gets its level, and the sentences of the sources it rests on. The words the window shows are in `preck/shell/src/search_engines.rs`; a test holds the two together.

Every policy was read on 1 January 2027, without an account and with optional cookies refused. A release reads again every policy that was read more than six months before it ([releasing](../../releasing.md)).

## How an engine gets its level

The same three questions for all, answered only from the engine's own privacy policy and its help pages on privacy, partners and advertising. Where a company has a policy for Europe, we read that one:

1. Does it say that searches are not kept together with the IP address or another mark of the person or device?
2. Does it say that it passes neither the IP address (whole or in part) nor such a mark to another company with the search?
3. Does it say that it makes no profile for advertising?

**High:** yes to all three. **Medium:** yes to 3, no or not stated at 1 or 2. **Low:** no or not stated at 3. The page shows the level as a word and as a shape, three bars of which three, two or one are filled.

A company that hosts an engine or keeps attacks off it sees the IP address of every request, for all engines alike; it is not counted as passing the address on with the search. Nobody can pay for a level or a place: the list is sorted by level, then by name. No address carries a code of a partner. No logo is shown.

| Engine | 1 | 2 | 3 | Level |
| --- | --- | --- | --- | --- |
| DuckDuckGo | yes | yes | yes | High |
| Mojeek | yes | yes | yes | High |
| Startpage | yes | yes | yes | High |
| Brave Search | yes | no | yes | Medium |
| Ecosia | no | no | yes | Medium |
| Qwant | no | no | yes | Medium |
| Yahoo | not stated | no | yes | Medium |
| Bing | no | not stated | no | Low |
| Google | no | not stated | no | Low |

Brave Search is the default ([decision 2](../ux-direction.md#7-decisions-for-the-owner), changed on 1 January 2027, issue #2711; Qwant until then). It has the level that the questions give, like every other.

## Result pages

Qwant, Ecosia and Mojeek: results not seen by us: asked for a check against robots, in Edge too (Qwant). No check was solved. For Ecosia and Mojeek no other browser was tried.

## Brave Search

By its own privacy policy and help pages, it keeps nothing that links a search to you and builds no profile of you, but it sends some shopping searches to Amazon with a shortened IP address.

In its row: "No profile; some shopping searches also go to Amazon."

Policy: <https://search.brave.com/help/privacy-policy>. Company: United States (<https://brave.com/terms-of-use/>, San Francisco).

1. "We do not store any additional data associated with the search query that could link it with an individual user, their device, or IP address."
2. "Brave Search will use the IP address broadcast by your device but without sharing that IP address and without storing it." The sentence stands under local results; with it the policy says "Brave Search results are served solely from this index." **Our reading:** this is said of local results only. The help page <https://search.brave.com/help/integrations>, read on 1 January 2027, says that "For queries with shopping intent that we would consider relevant for Amazon, Brave provides Amazon with" the query, the user agent and a "Truncated IP address" (IPv4: "Only top 24 bits", IPv6: "Only top 48 bits"). The answer is therefore no.
3. "We cannot link the measurement data back to individuals or their devices, nor build profiles of individuals or their devices over time."

Keeps: "we collect and store de-identified search query data which includes the plain text of the search query itself, the device platform, operating system, country, language and the date"; "IP addresses are not retained but are deleted within seconds." Of its AI answers it says "Nebius never sees your IP address". Results: "Brave Search results are served solely from this index."

## DuckDuckGo

By its own privacy policy, it keeps no IP address or other identifier with searches, shares nothing that ties a search to you and builds no profile of you.

In its row: "Keeps no identifier with searches; builds no profile."

Policy: <https://duckduckgo.com/privacy>. Company: United States (<https://duckduckgo.com/about>, Paoli, PA).

1. "We don’t save your IP address alongside your searches, Duck.ai chats, or visits to our websites, and we never log IP addresses to disk that could be tied back to you."
2. "we never share any information with them that could tie your searches, chats, or website visits to you personally". Its help page adds: "no unique identifiers are passed in that process (e.g., your IP address)" (<https://duckduckgo.com/duckduckgo-help-pages/results/sources>).
3. "search ads on DuckDuckGo are based on the search results page you’re viewing, and not based on you as a person."

A press on an advertisement, which is not the search, goes through Microsoft's network. Keeps: "we only save these anonymous search queries". Results: "we have more traditional links and images in our search results too, which we largely source from Bing" (<https://help.duckduckgo.com/duckduckgo-help-pages/results/sources>).

## Mojeek

By its own privacy policy, it records no IP address, sends no identifier to anyone and makes no profile.

In its row: "Records no IP address and makes no profile."

Policy: <https://www.mojeek.com/about/privacy/>. Company: United Kingdom (the policy: "registered in England").

1. "We do not record IP addresses."
2. "We never send your IP address, cookies or any identifier" (to the company of the advertisements, which is sent the search words and a country code).
3. "We don't use any identifiers, fingerprinting or profiles"

The exception it names itself, which the window says under what it keeps: "our servers send adMarketplace your search terms and a two-letter country code only". Its help page names the companies of the advertisements in the plural: "The only data Mojeek passes to these providers is a search query and a country code." (<https://www.mojeek.com/support/ads/>).

Keeps: "Logs are deleted after 90 days." and "A search term is kept in those statistics only if it was searched at least 20 times". Results: its own index, "providing its own unique and unbiased search results" (<https://www.mojeek.com/about/>).

## Startpage

By its own privacy policy, it takes your IP address off a search before it passes it on, logs no searches and makes no profile.

In its row: "Takes your IP address off searches and logs none."

Policy: <https://www.startpage.com/en/privacy-policy>. Company: Netherlands.

1. "We don’t record your IP address". "We don’t log your searches." The one exception it names is robots: "we register and block the offending IP address".
2. "When you search, your query is automatically stripped of unnecessary metadata including your IP address and other identifying information. We send the anonymized search query to our search and content providers"
3. "No tracking. No profiling!"

**Open before a release:** Startpage's support pages refuse a direct fetch (403), so a person opens them once in a normal window and looks for anything against these answers.

The window says the exception under what it keeps. Results: "We get our search results from Google and Microsoft Bing" (<https://support.startpage.com/hc/en-us/articles/5138782571796>).

## Ecosia

By its own privacy policy, it makes no personal profile of you, but it keeps your IP address for a time and sends it with your search to Microsoft Bing or Google.

In its row: "No profile, but keeps your IP address and passes it on."

Policy: <https://www.ecosia.org/privacy>. Company: Germany.

1. No: "On Ecosia, we anonymize your IP address after a maximum of 7 days."
2. No: "Your IP address and search terms are automatically shared with our search partners, Microsoft Bing or Google, when you search."
3. Yes: "We don’t compile your data in order to create a personal profile." and "the advertisements you see are not personalized".

Keeps: the sentence at 1. Of the partners it says: "For more information on how our search partners handle and protect your data, please see their privacy statements".

Results: "Search results and related ads on Ecosia come from our partners Microsoft Bing, Google and EUSP (European Search Perspective)" (<https://support.ecosia.org/article/579-search-results-providers>); EUSP is the index it builds with Qwant.

## Qwant

By its own privacy policy, it makes no advertising profile without your consent, but it keeps a scrambled form of your IP address and sends part of the address, and for security sometimes all of it, to Microsoft.

In its row: "No ad profile unless you agree; your IP can go to Microsoft."

Policy: <https://help.qwant.com/hc/en-us/articles/51727570783761-Privacy-policy>. Company: France.

1. No: without consent it collects a "salted hash of the IP address (with a salt changing at the latest every three months)" with the date and the search fields.
2. No: it may pass to Microsoft "The first three bytes of your IP address" and "The salted hash generated from your IP address, your User Agent and a salt". It goes on: "for the purposes of security and reliability of our partner’s services (detection of spam, automated activity, fraudulent clicks on advertisements, etc.), Qwant may also collect and transfer to this partner your full IP address."
3. Yes: "we do not display targeted advertising and do not integrate any cookie."

Keeps: "By Qwant: This data is aggregated and retained by Qwant for 25 months." Results: Microsoft's "when we do not ourselves have the answers to your queries".

## Bing

By its own privacy policy, it uses your searches with your IP address and cookie identifiers, and can personalise ads with what you searched for.

In its row: "Uses your searches, IP and cookies; can personalise ads."

Policy: <https://www.microsoft.com/en-us/privacy/privacystatement>. Company: United States (Redmond).

1. No: "we will use that data (which could take the form of text, voice data, or an image), along with your IP address, location, the unique identifiers contained in our cookies or similar technologies"
2. Not stated. It says "We share some de-identified data from Bing and Bing-powered experiences with selected third parties."
3. No: "Where permitted, ads can also be personalized using information about you collected over time, like demographic data, location, search queries, interests"

The part of the statement about Bing that was read names no time for which searches are kept.

**Open before a release:** Microsoft's statement for Europe also speaks of consent to personalised advertising. Whether that changes the answer to question 3 is still to be decided; until then it is no.

## Google

By its own privacy policy, it can show you ads based on your interests and activity, searches among them, depending on your settings.

In its row: "Can show ads based on your searches and activity."

Policy: <https://policies.google.com/privacy>. Company: United States.

1. No: "when you’re not signed in to a Google Account, we store the information we collect with unique identifiers tied to the browser, application, or device you’re using."
2. Not stated.
3. No: "Depending on your settings, we may also show you personalized ads based on your interests, activity". Its example is a search: "if you search for “mountain bikes,” in Search you may see ads for sports equipment on YouTube". With optional cookies refused the answer is the same: "Even if you reject cookies and similar technologies used for personalization, you may continue to see personalized ads using other identifiers unless you turn off personalized ads." (<https://policies.google.com/technologies/cookies>)

Keeps: "Terms you search for"; "we anonymize advertising data in server logs by removing part of the IP address after 9 months and cookie information after 18 months" (<https://policies.google.com/technologies/retention>).

## Yahoo

By its own privacy policy for Europe, it makes an advertising profile of you only with your consent, but it shares your searches and technical identifiers with its search partners.

In its row: "Profiles only with consent; shares searches with partners."

Policy: <https://legal.yahoo.com/ie/en/yahoo/privacy/index.html>, version 1.3 of November 2026, the policy for the European Union. Company: Ireland (Yahoo International Limited, Dublin).

1. Not stated.
2. No: "Search partners receive your online activity information, technical identifiers and approximate geolocation information."
3. Yes, without consent: "If you withhold or withdraw your consent for us to use your personal information to target and deliver advertising to you, we will still show you ads, but these ads will not be tailored to you based on these categories of information." With consent it builds an advertising interest profile.

Keeps: "We generally store your information for as long as is necessary for" the purposes that the policy lists. Results: "All algorithmic search results for Yahoo Search are provided by Microsoft Bing" (<https://en-maktoob.help.yahoo.com/kb/SLN35619.html>).
