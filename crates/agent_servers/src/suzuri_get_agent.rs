//! SUZURI: gets an agent that nobody has added yet, once somebody asks for it. So far that is
//! Claude alone, and what is said about it names it.

use std::time::Duration;

use acp_thread::LoadError;
use fs::Fs;
use gpui::{AsyncApp, Entity, FutureExt as _};
use project::{
    AgentId, AgentRegistryStore, AgentServerStore, AgentServersUpdated,
    agent_registry_store::add_registry_agent, agent_server_store::AllAgentServersSettings,
};
use settings::Settings as _;

pub(crate) const GETTING: &str = "Getting Claude…";
const NOT_FETCHED: &str =
    "Claude could not be fetched. Check the internet connection, then press Retry.";
const NOT_FOR_THIS_COMPUTER: &str = "There is no Claude for this kind of computer.";
const NOT_ADDED: &str =
    "Claude could not be added to the settings. Look for a mistake in them, then press Retry.";
/// How long it may take until settings that were written are heard of.
const LONGEST_WAIT: Duration = Duration::from_secs(20);

/// What is said when the program itself cannot be had. The reason is for the log.
pub(crate) fn not_fetched(reason: &anyhow::Error) -> LoadError {
    log::error!("could not get Claude: {reason:#}");
    LoadError::NotFetched(NOT_FETCHED.into())
}

/// Adds `id` to the settings as the list of agents does, and waits until `store` knows it. An
/// entry that is there already stays as it is.
pub(crate) async fn get(
    id: &AgentId,
    store: &Entity<AgentServerStore>,
    cx: &mut AsyncApp,
) -> Result<(), LoadError> {
    find(id, cx).await?;
    let (tell, told) = async_channel::bounded(1);
    let _watch = cx.update(|cx| {
        cx.subscribe(store, move |_, _: &AgentServersUpdated, _| {
            tell.try_send(()).ok();
        })
    });
    let added = cx.update(|cx| {
        let is_there = AllAgentServersSettings::get_global(cx).contains_key(id.as_ref());
        (!is_there).then(|| add_registry_agent(id.to_string(), <dyn Fs>::global(cx), cx))
    });
    if let Some(added) = added {
        let written = added.await.map_err(anyhow::Error::from);
        if let Err(error) = written.and_then(|written| written) {
            log::error!("could not add Claude to the settings: {error:#}");
            return Err(LoadError::NotFetched(NOT_ADDED.into()));
        }
    }
    let executor = cx.background_executor().clone();
    let is_known = async {
        while !store.read_with(cx, |store, _| store.external_agents.contains_key(id)) {
            if told.recv().await.is_err() {
                return false;
            }
        }
        true
    };
    if matches!(
        is_known.with_timeout(LONGEST_WAIT, &executor).await,
        Ok(true)
    ) {
        Ok(())
    } else {
        log::error!("Claude is in the settings, and still not known");
        Err(LoadError::NotFetched(NOT_FETCHED.into()))
    }
}

/// Waits until the list of agents holds `id`, and fetches the list anew if it does not.
async fn find(id: &AgentId, cx: &mut AsyncApp) -> Result<(), LoadError> {
    let not_fetched = || LoadError::NotFetched(NOT_FETCHED.into());
    let list = cx
        .update(|cx| AgentRegistryStore::try_global(cx))
        .ok_or_else(not_fetched)?;
    let (tell, told) = async_channel::bounded(1);
    let _watch = cx.update(|cx| {
        cx.observe(&list, move |_, _| {
            tell.try_send(()).ok();
        })
    });
    let mut has_asked = false;
    loop {
        let found = list.update(cx, |list, cx| {
            let found = list
                .agent(id)
                .map(|agent| agent.supports_current_platform());
            if found.is_none() && !has_asked {
                // A request already in flight serves this window too.
                has_asked = true;
                if !list.is_fetching() {
                    list.refresh(cx);
                }
            }
            (found, list.is_fetching())
        });
        match found {
            (Some(true), _) => return Ok(()),
            (Some(false), _) => return Err(LoadError::NotFetched(NOT_FOR_THIS_COMPUTER.into())),
            (None, false) => return Err(not_fetched()),
            (None, true) => told.recv().await.map_err(|_| not_fetched())?,
        }
    }
}
