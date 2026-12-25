# ADR-0037: The plugin host may load plugins under any licence

- Status: Accepted
- Status note: Items 5 (the wording of the permission) and 7 (who approves the wording of the exception for components and scripts) are proposed, awaiting owner review.
- Date: 2026-12-25

## Context

The plugin host (ADR-0002) is the program of ours that will load CLAP and VST3 plugins into its own process. It is application code and therefore under GPL-3.0-or-later (ADR-0017 item 1). It is to use our crates for crash reports, logs and errors, and the crates that these need. All of them are under the same licence, except the protocol crates (ADR-0017 item 2a).

- ADR-0017 item 3 allows any licence for components that connect across a process boundary, and for scripts. A plugin inside the plugin host is neither.
- The FAQ of the GNU licences says that a program and the plugins that it links dynamically form a single combined program if they call each other's functions and share data structures ([GPLPlugins](https://www.gnu.org/licenses/gpl-faq.html#GPLPlugins)). Most commercial plugins are not under a licence that the GPL allows in such a combination (inferred).
- The GPL does not restrict a user who makes and runs such a combination and passes it on to nobody (GPL-3.0 section 2). The doubt is above all about those who pass on the plugin host together with a plugin. By the FAQ it reaches the makers of plugins too: a plugin that forms one program with a program under the GPL has to be under the GPL or a compatible licence ([GPLAndPlugins](https://www.gnu.org/licenses/gpl-faq.html#GPLAndPlugins)).
- Section 7 of the GPL-3.0 allows additional permissions. The FAQ says that only the copyright holders can give one, and not for the code of others, and it has a text for it ([GPLIncompatibleLibs](https://www.gnu.org/licenses/gpl-faq.html#GPLIncompatibleLibs)). If a permission covers only a part of a program, the whole program stays under the GPL without it (GPL-3.0 section 7).

The owner decided on 2026-12-25 that the plugin host is under GPL-3.0-or-later with an additional permission to load nonfree plugins, and that the owner reads the wording before the first release instead of a lawyer.

ADR-0017 item 3 sends the wording of another exception, for scripts and for components across a process boundary, to legal review. The owner's answer was not about that wording. Both are to allow a combination with code under any licence, so item 7 proposes the same way for both.

## Decision

1. The plugin host is licensed GPL-3.0-or-later with an additional permission, under section 7 of the GPL-3.0, so that it can load nonfree plugins (owner decision, 2026-12-25). Loading one needs no permission (GPL-3.0 section 2); what the permission allows is to pass on the plugin host combined with such plugins. Item 5 has the wording. Everything else in ADR-0017 item 1 holds for the plugin host too.
2. The permission is given for all code under GPL-3.0-or-later that the plugin host consists of. This includes the crates of ours that it links, also through other crates, as far as they are part of the plugin host. The plugin host links no code of other people under the GPL unless its copyright holders have given the same permission.
3. The permission ends at the plugin host, and its text names the plugin host for that reason. It is not given for the rest of the application, nor for a crate of item 2 where another program uses it. No other process loads CLAP or VST3 plugins (ADR-0002).
4. The text of the permission stands in a file beside the source of the plugin host. Every source file that the permission covers has a notice that says where the text is (GPL-3.0 section 7). A release that has the plugin host has the text too.
5. The text of the permission is:

   > Additional permission under GNU GPL version 3 section 7
   >
   > If you modify the plugin host of UtaiEditor, or any work based on it, by linking or combining it with plugins that communicate with it solely through the CLAP or the VST3 plugin interface, the licensors of the plugin host grant you additional permission to convey the resulting work, whatever the licence of those plugins is.

   The notice in a source file is:

   > As part of the plugin host of UtaiEditor, this file has the additional permission in [path of the file with the text].

   (proposed, awaiting owner review)
6. Supersedes ADR-0017 item 3. Third-party components that connect across a process boundary (ADR-0002, ADR-0003) and scripts that use the script API (ADR-0006) may use any licence. The SDK states this as a plugin exception. Its exact wording is reviewed before the first release; item 7 says by whom.
7. The owner reviews and approves the wording of the exception of item 6, instead of a legal review. (proposed, awaiting owner review)

## Consequences

- Nonfree plugins can be used, and the plugin host keeps our crash reports, logs and error codes.
- Whoever passes on a copy of the plugin host may leave the permission out (GPL-3.0 section 7), and whoever changes it need not give the permission for their own code.
- Harder: code of other people under the GPL cannot be linked into the plugin host without their permission. Contributions to the code of item 2 need the same permission; the contributor terms are open in ADR-0017.
- Harder: the crates that the plugin host shares with other processes need the notice of item 5, also those that it links only through another crate.
- Risk: whether the permission says what we mean is a legal question that no lawyer has looked at. For that reason the text follows the one of the FAQ closely. It differs in that it names our program, names an interface in place of a library, and allows any licence of the plugins.
- Risk: item 3 holds only as long as the plugin host and the audio process are two programs. The FAQ treats shared memory with complex data structures much like dynamic linking (GPLPlugins). The exchange of audio between the two is open in ADR-0003; for this reason it has to keep to plain arrays and simple values, as ADR-0017 item 4 asks of the AGPL component.
- The reviews that ADR-0017 items 9 and 10 ask for (the separation of the SoVITS component, and an ASIO build) are not changed by this ADR.

## Alternatives considered

- The plugin host under MIT or Apache-2.0. Not chosen: a crate under these licences never depends on one under the GPL (ADR-0017 item 2a). So it could not use our crates for crash reports, logs and errors unless those changed their licence too.
- The GPL without an additional permission. Rejected: whoever passed on the plugin host together with a nonfree plugin could break its licence, although loading such plugins is what it is for.
- The permission for the whole application. Not chosen: nothing outside the plugin host loads such plugins.
- The text of the FAQ with "this Program", in the shared crates too. Not chosen: in a file of a shared crate this would not say which program is meant, and core and the audio process use the same crates.

## Open questions

- How a check makes sure that the plugin host links no other code under the GPL (item 2), and that every source file under the permission has its notice (item 4).
- Which licence expression the manifests and the SPDX lines of the source files have, in the plugin host and in the crates of item 2. The SPDX list has [GPL-3.0-linking-exception](https://spdx.org/licenses/GPL-3.0-linking-exception.html), whose text is written for one named library.
