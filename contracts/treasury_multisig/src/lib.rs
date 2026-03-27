#![no_std]
//! Treasury Multi-sig — Stella Polymarket
//!
//! M-of-N approval scheme for treasury withdrawals.
//!
//! # Rules
//! - Zero-float: i128 with 7-decimal precision.
//! - Auth enforcement: every state-changing fn calls `address.require_auth()`.
//! - Storage rent: every write calls `extend_ttl`.

use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Bytes, Env, Vec};

// ── Constants ─────────────────────────────────────────────────────────────────
const TTL_MIN: u32 = 100;
const TTL_MAX: u32 = 1_000_000;

// ── Storage keys ──────────────────────────────────────────────────────────────
#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Signers,
    Threshold,
    Token,
    NextId,
    Proposal(u64),
    Approval(u64, Address),
}

// ── Types ─────────────────────────────────────────────────────────────────────
#[contracttype]
#[derive(Clone)]
pub struct WithdrawalProposal {
    pub id: u64,
    pub recipient: Address,
    pub amount: i128,
    pub memo: Bytes,
    pub approvals: u32,
    pub executed: bool,
    pub cancelled: bool,
}

// ── Contract ──────────────────────────────────────────────────────────────────
#[contract]
pub struct TreasuryMultisig;

#[contractimpl]
impl TreasuryMultisig {
    // ── Initialisation ────────────────────────────────────────────────────────

    pub fn initialize(env: Env, signers: Vec<Address>, threshold: u32, token: Address) {
        assert!(
            !env.storage().instance().has(&DataKey::Threshold),
            "already initialized"
        );
        assert!(threshold > 0, "threshold must be > 0");
        assert!(
            threshold <= signers.len(),
            "threshold exceeds signer count"
        );
        env.storage().instance().set(&DataKey::Signers, &signers);
        env.storage().instance().set(&DataKey::Threshold, &threshold);
        env.storage().instance().set(&DataKey::Token, &token);
        env.storage().instance().set(&DataKey::NextId, &0_u64);
        env.storage().instance().extend_ttl(TTL_MIN, TTL_MAX);
    }

    // ── Proposal lifecycle ────────────────────────────────────────────────────

    /// Create a withdrawal proposal. Returns the new proposal ID.
    pub fn propose_withdrawal(
        env: Env,
        proposer: Address,
        recipient: Address,
        amount: i128,
        memo: Bytes,
    ) -> u64 {
        proposer.require_auth();
        assert!(Self::is_signer(&env, &proposer), "not a signer");
        assert!(amount > 0, "amount must be positive");

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap();
        let proposal = WithdrawalProposal {
            id,
            recipient,
            amount,
            memo,
            approvals: 0,
            executed: false,
            cancelled: false,
        };
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(id), &proposal);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Proposal(id), TTL_MIN, TTL_MAX);

        env.storage().instance().set(&DataKey::NextId, &(id + 1));
        env.storage().instance().extend_ttl(TTL_MIN, TTL_MAX);
        id
    }

    /// Record a signer's approval for a proposal.
    pub fn approve_withdrawal(env: Env, signer: Address, proposal_id: u64) {
        signer.require_auth();
        assert!(Self::is_signer(&env, &signer), "not a signer");

        let mut proposal: WithdrawalProposal = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");
        assert!(!proposal.executed, "already executed");
        assert!(!proposal.cancelled, "proposal cancelled");

        let approval_key = DataKey::Approval(proposal_id, signer.clone());
        assert!(
            !env.storage().persistent().has(&approval_key),
            "already approved"
        );

        env.storage().persistent().set(&approval_key, &true);
        env.storage()
            .persistent()
            .extend_ttl(&approval_key, TTL_MIN, TTL_MAX);

        proposal.approvals += 1;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Proposal(proposal_id), TTL_MIN, TTL_MAX);
    }

    /// Execute a proposal once the approval threshold is met.
    pub fn execute_withdrawal(env: Env, caller: Address, proposal_id: u64) {
        caller.require_auth();
        assert!(Self::is_signer(&env, &caller), "not a signer");

        let mut proposal: WithdrawalProposal = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");
        assert!(!proposal.executed, "already executed");
        assert!(!proposal.cancelled, "proposal cancelled");

        let threshold: u32 = env.storage().instance().get(&DataKey::Threshold).unwrap();
        assert!(proposal.approvals >= threshold, "threshold not met");

        let token: Address = env.storage().instance().get(&DataKey::Token).unwrap();
        token::Client::new(&env, &token).transfer(
            &env.current_contract_address(),
            &proposal.recipient,
            &proposal.amount,
        );

        proposal.executed = true;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Proposal(proposal_id), TTL_MIN, TTL_MAX);
        env.storage().instance().extend_ttl(TTL_MIN, TTL_MAX);
    }

    /// Cancel a proposal (any signer can cancel).
    pub fn cancel_withdrawal(env: Env, signer: Address, proposal_id: u64) {
        signer.require_auth();
        assert!(Self::is_signer(&env, &signer), "not a signer");

        let mut proposal: WithdrawalProposal = env
            .storage()
            .persistent()
            .get(&DataKey::Proposal(proposal_id))
            .expect("proposal not found");
        assert!(!proposal.executed, "already executed");

        proposal.cancelled = true;
        env.storage()
            .persistent()
            .set(&DataKey::Proposal(proposal_id), &proposal);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Proposal(proposal_id), TTL_MIN, TTL_MAX);
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn is_signer(env: &Env, addr: &Address) -> bool {
        let signers: Vec<Address> = env.storage().instance().get(&DataKey::Signers).unwrap();
        signers.contains(addr)
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Bytes, Env, Vec};

    fn make_signers(env: &Env, n: u32) -> Vec<Address> {
        let mut v = Vec::new(env);
        for _ in 0..n {
            v.push_back(Address::generate(env));
        }
        v
    }

    fn setup(
        n: u32,
        threshold: u32,
    ) -> (Env, Vec<Address>, Address, TreasuryMultisigClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let signers = make_signers(&env, n);
        let admin = signers.get(0).unwrap();
        let token_id = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        let contract_id = env.register(TreasuryMultisig, ());
        let client = TreasuryMultisigClient::new(&env, &contract_id);
        client.initialize(&signers, &threshold, &token_id);

        // Fund the contract.
        let token_admin = soroban_sdk::token::StellarAssetClient::new(&env, &token_id);
        token_admin.mint(&contract_id, &1_000_0000000_i128);

        (env, signers, token_id, client)
    }

    #[test]
    fn test_2_of_3_full_lifecycle() {
        let (env, signers, token_id, client) = setup(3, 2);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"payout");
        let amount = 100_0000000_i128;

        let pid = client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &amount, &memo);
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
        client.approve_withdrawal(&signers.get(1).unwrap(), &pid);

        let token = soroban_sdk::token::Client::new(&env, &token_id);
        let bal_before = token.balance(&recipient);
        client.execute_withdrawal(&signers.get(0).unwrap(), &pid);
        assert_eq!(token.balance(&recipient), bal_before + amount);
    }

    #[test]
    fn test_3_of_5_full_lifecycle() {
        let (env, signers, token_id, client) = setup(5, 3);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"grant");
        let amount = 50_0000000_i128;

        let pid = client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &amount, &memo);
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
        client.approve_withdrawal(&signers.get(1).unwrap(), &pid);
        client.approve_withdrawal(&signers.get(2).unwrap(), &pid);

        let token = soroban_sdk::token::Client::new(&env, &token_id);
        let bal_before = token.balance(&recipient);
        client.execute_withdrawal(&signers.get(3).unwrap(), &pid);
        assert_eq!(token.balance(&recipient), bal_before + amount);
    }

    #[test]
    #[should_panic(expected = "threshold not met")]
    fn test_below_threshold_cannot_execute() {
        let (env, signers, _token_id, client) = setup(3, 2);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"test");
        let pid =
            client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &10_0000000_i128, &memo);
        // Only 1 approval, threshold is 2.
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
        client.execute_withdrawal(&signers.get(0).unwrap(), &pid);
    }

    #[test]
    #[should_panic(expected = "not a signer")]
    fn test_non_signer_approve_panics() {
        let (env, signers, _token_id, client) = setup(3, 2);
        let outsider = Address::generate(&env);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"test");
        let pid =
            client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &10_0000000_i128, &memo);
        client.approve_withdrawal(&outsider, &pid);
    }

    #[test]
    #[should_panic(expected = "not a signer")]
    fn test_non_signer_propose_panics() {
        let (env, _signers, _token_id, client) = setup(3, 2);
        let outsider = Address::generate(&env);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"test");
        client.propose_withdrawal(&outsider, &recipient, &10_0000000_i128, &memo);
    }

    #[test]
    #[should_panic(expected = "threshold not met")]
    fn test_cancel_prevents_execution() {
        let (env, signers, _token_id, client) = setup(3, 2);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"test");
        let pid =
            client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &10_0000000_i128, &memo);
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
        client.approve_withdrawal(&signers.get(1).unwrap(), &pid);
        client.cancel_withdrawal(&signers.get(0).unwrap(), &pid);
        // Cancelled — execute should panic (cancelled check fires before threshold check,
        // but we test the cancelled path here).
        client.execute_withdrawal(&signers.get(0).unwrap(), &pid);
    }

    #[test]
    #[should_panic(expected = "already approved")]
    fn test_already_approved_panics() {
        let (env, signers, _token_id, client) = setup(3, 2);
        let recipient = Address::generate(&env);
        let memo = Bytes::from_slice(&env, b"test");
        let pid =
            client.propose_withdrawal(&signers.get(0).unwrap(), &recipient, &10_0000000_i128, &memo);
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
        // Duplicate approval.
        client.approve_withdrawal(&signers.get(0).unwrap(), &pid);
    }
}
